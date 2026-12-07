#!/usr/bin/env python3
"""Prepare the frozen inputs, build generated consumers and optionally time the Vec import."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "host.json").read_text())
ORIGINAL = PINS["source"]
HASHMAP_SOURCE = "ef55ff1be55fdbbb393ad89d677a1741c4ecb466"
INPUTS = ["Cargo.toml", "Cargo.lock", "README.md", "build.rs", "src", "proto/codec_cases.proto", "vendor/google"]
PATCHES = {"base": None, "candidate": "position-index.patch", "refined": "sampled-index.patch",
           "adopted": None}


def checked(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="new scratch directory")
    parser.add_argument("--repo", type=Path, default=HERE.parents[2])
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--hashmap-stages", action="store_true",
                        help="rebuild only the borrowed and owned HashMap comparison at its measured source")
    parser.add_argument("--include-trials", action="store_true", help="also build the held runtime variants")
    parser.add_argument("--measure", action="store_true", help="repeat the timing and allocator capture for the selected comparison")
    parser.add_argument("--target-dir", type=Path, help="optional warm Cargo target")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=False)
    source = work / "source"
    source.mkdir()
    source_ref = HASHMAP_SOURCE if args.hashmap_stages else ORIGINAL
    with tempfile.TemporaryFile(dir=work) as stream:
        checked("git", "-C", args.repo, "archive", source_ref, *INPUTS, stdout=stream)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            archive.extractall(source, filter="data")

    consumer = work / "consumer"
    code = consumer / "src"
    code.mkdir(parents=True)
    old_evidence = args.repo / "docs/evidence/owned-map-keys-20261207"
    pins = json.loads((old_evidence / "host.json").read_text())
    for name in ("Cargo.toml", "Cargo.lock", "src/cpu.rs"):
        shutil.copyfile(old_evidence / "consumer" / name, consumer / name)
    for label, filename in [("native", "pbrs.rs"), ("prost", "prost.rs")]:
        data = gzip.decompress((old_evidence / (label + ".rs.gz")).read_bytes())
        if hashlib.sha256(data).hexdigest() != pins["bindings_sha256"][label]:
            raise ValueError(f"{label} does not match measured bindings")
        (code / filename).write_bytes(data)
    if args.hashmap_stages:
        shutil.copyfile(HERE / "hashmap-stages.rs", code / "main.rs")
    else:
        with tarfile.open(HERE / "trial-sources.tar.gz", "r:gz") as archive:
            archive.extractall(work, filter="data")
        for name in ("main.rs", "panic.rs", "owned_hash.rs"):
            shutil.copyfile(work / "probe" / name, code / name)
        shutil.copyfile(HERE / "adoption.rs", code / "adoption.rs")
        with (consumer / "Cargo.toml").open("a") as manifest:
            for name in ("panic", "owned_hash", "adoption"):
                manifest.write(f'\n[[bin]]\nname = "{name}"\npath = "src/{name}.rs"\n')

    runtime = source / "src/map.rs"
    original = runtime.read_bytes()
    bins = work / "bin"
    bins.mkdir()
    target = args.target_dir.resolve() if args.target_dir else work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="1")
    os.sched_setaffinity(0, {args.cpu})

    def build(name, tag, arguments=("verify",), modes=("time", "counts")):
        for mode in modes:
            features = ["--features", "allocations"] if mode == "counts" else []
            checked("cargo", "+1.100.0", "build", "--release", "--locked", "--offline", "--bin",
                    name, *features, cwd=consumer, env=env)
            binary = bins / (tag + "-" + mode)
            shutil.copy2(target / "release" / name, binary)
            checked(binary, *arguments)

    if args.hashmap_stages:
        if args.prepare_only:
            return
        build("owned-map-key-screen", "stage")
        variants = ["stage"]
        if args.include_trials:
            patch = gzip.decompress((HERE / "hashmap-constructor.patch.gz").read_bytes())
            checked("git", "apply", "--no-index", "--whitespace=error", "-", cwd=source, input=patch)
            build("owned-map-key-screen", "direct")
            for mode in ("time", "counts"):
                (bins / f"unchanged-{mode}").symlink_to(f"stage-{mode}")
            variants += ["direct", "unchanged"]
        if args.measure:
            checked(sys.executable, "-B", HERE / "hashmap_stages.py", "--measure", work,
                    "--cpu", str(args.cpu), "--build", *variants)
        return

    for tag, patch in PATCHES.items():
        runtime.write_bytes(original)
        if tag == "adopted":
            runtime.write_bytes(subprocess.check_output(
                ["git", "-C", args.repo, "show", PINS["source_after"] + ":src/map.rs"]))
        elif patch:
            checked("git", "apply", "--no-index", HERE / patch, cwd=source)
        if hashlib.sha256(runtime.read_bytes()).hexdigest() != PINS["measured_map_rs_sha256"][tag]:
            raise ValueError(f"{tag} source hash mismatch")
        if args.prepare_only:
            continue
        if tag in ("base", "adopted") or args.include_trials:
            build("owned-map-key-screen", tag)
        if tag == "adopted":
            build("adoption", "import")
        if tag == "base" and args.include_trials:
            build("owned_hash", "shipping-hash")
        if tag == "refined" and args.include_trials:
            build("panic", "refined-panic", (), ("time",))
    if args.measure and not args.prepare_only:
        checked(sys.executable, "-B", work / "adopt-screen.py", str(args.cpu))


if __name__ == "__main__":
    main()
