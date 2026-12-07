#!/usr/bin/env python3
"""Build the two measured runtimes with identical native and Prost generated consumers."""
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
BEFORE = PINS["source_before"]
AFTER = PINS["source_after"]
INPUTS = ("Cargo.toml", "Cargo.lock", "README.md", "build.rs", "src", "vendor/google",
          "proto/codec_cases.proto")
CHANGES = ("src/lazy.rs", "src/map.rs", "src/tree_map.rs")


def extract(repo, source, revision, files):
    with tempfile.TemporaryFile(dir=source.parent) as stream:
        subprocess.run(["git", "-C", repo, "archive", revision, *files], stdout=stream, check=True)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            archive.extractall(source, filter="data")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="new scratch directory")
    parser.add_argument("--repo", type=Path, default=HERE.parents[2])
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    parser.add_argument("--prepare-only", action="store_true", help="verify and extract frozen inputs")
    parser.add_argument("--build-only", action="store_true", help="verify consumers without a new timing run")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=False)
    source = work / "source"
    source.mkdir()
    extract(args.repo, source, BEFORE, INPUTS)
    changed_files = subprocess.check_output(["git", "-C", args.repo, "diff", "--name-only",
                                             BEFORE, AFTER, "--", *INPUTS], text=True).splitlines()
    if set(changed_files) != set(CHANGES):
        raise ValueError("measured revisions differ outside the three runtime files")
    schema = source / "proto/codec_cases.proto"
    if hashlib.sha256(schema.read_bytes()).hexdigest() != PINS["schema_sha256"]:
        raise ValueError("codec_cases.proto differs from the measured schema")

    for label, name in (("native", "native/codec_cases.rs"), ("ordered", "ordered/codec_cases.rs"),
                        ("prost", "native/prost.rs")):
        data = gzip.decompress((HERE / f"{label}.rs.gz").read_bytes())
        if hashlib.sha256(data).hexdigest() != PINS["bindings_sha256"][label]:
            raise ValueError(f"{label} bindings hash mismatch")
        path = work / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(data)
    consumer = work / "consumer"
    shutil.copytree(HERE / "consumer", consumer)
    if hashlib.sha256((consumer / "Cargo.lock").read_bytes()).hexdigest() != PINS["consumer_lock_sha256"]:
        raise ValueError("consumer lockfile hash mismatch")
    if args.prepare_only:
        return

    os.sched_setaffinity(0, {args.cpu})
    target = work / "target"
    env = dict(os.environ, GEN_NATIVE=str(work / "native"), GEN_TREE=str(work / "ordered"),
               CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="1")
    build = ["cargo", "+1.100.0", "build", "--release", "--locked", "--offline",
             "--bin", "owned-map-key-screen"]
    unsupported = subprocess.run([*build, "--features", "owned-string"], cwd=consumer,
                                 env=env, capture_output=True, text=True)
    (work / "original-string.stderr").write_text(unsupported.stderr)
    if unsupported.returncode == 0 or "MapQuery<LazyStr>" not in unsupported.stderr:
        raise ValueError("baseline did not reproduce the missing generated String-key API")
    binaries = work / "bin"
    binaries.mkdir()
    for tag in ("base", "after", "string"):
        if tag == "after":
            extract(args.repo, source, AFTER, CHANGES)
            # Git gives archive entries a commit timestamp. Ensure Cargo rebuilds the
            # same path even when replaying older commits after the baseline build.
            for name in CHANGES:
                (source / name).touch()
        for mode in ("time", "counts"):
            features = []
            if tag == "string":
                features.append("owned-string")
            if mode == "counts":
                features.append("allocations")
            subprocess.run([*build, "--features", ",".join(features)], cwd=consumer,
                           env=env, check=True)
            saved = binaries / f"{tag}-{mode}"
            shutil.copy2(target / "release/owned-map-key-screen", saved)
            output = subprocess.check_output([saved, "verify"], text=True)
            retained = "false" if tag == "base" else "true"
            if output.strip() != f"native_retains={retained} ordered_retains={retained}":
                raise ValueError(f"unexpected key retention for {tag}/{mode}")
    capacity = subprocess.check_output(["cargo", "+1.100.0", "run", "--release", "--locked",
                                       "--offline", "--bin", "capacity"], cwd=consumer, env=env, text=True)
    if capacity != (HERE / "capacity.txt").read_text():
        raise ValueError("capacity/retention result changed")
    if not args.build_only:
        output = work / "observations.csv"
        subprocess.run([sys.executable, "-B", HERE / "capture.py", binaries, str(args.cpu), output],
                       check=True)
        subprocess.run([sys.executable, "-B", HERE / "report.py", output], check=True)


if __name__ == "__main__":
    main()
