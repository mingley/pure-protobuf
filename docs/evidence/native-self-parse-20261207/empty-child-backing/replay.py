#!/usr/bin/env python3
"""Restore the measured bindings, build their Cargo consumer and optionally measure."""
import argparse
import csv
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
PINS = json.loads((HERE / "environment.json").read_text())
FILES = ["Cargo.toml", "Cargo.lock", "README.md", "build.rs", "src", "vendor/google", "proto/codec_cases.proto"]


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def checked(path, name):
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    if digest != PINS["measured_inputs"][name]:
        raise ValueError(f"measured input changed: {name}")


def restore(work, repo, generator):
    source = work / "source"
    source.mkdir()
    with tempfile.TemporaryFile(dir=work) as stream:
        run("git", "-C", repo, "archive", PINS["runtime_source"], *FILES, stdout=stream)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            archive.extractall(source, filter="data")
    schema = source / "proto/codec_cases.proto"
    if hashlib.sha256(schema.read_bytes()).hexdigest() != PINS["schema"]:
        raise ValueError("schema changed")
    ref = repo / "docs/evidence/owned-map-keys-20261207"
    consumer = work / "consumer"
    consumer.mkdir()
    for profile in ("base", "direct"):
        (consumer / profile).mkdir()
    for name, saved in (("original.rs", "native.rs.gz"), ("prost.rs", "prost.rs.gz")):
        (consumer / name).write_bytes(gzip.decompress((ref / saved).read_bytes()))
    shutil.copyfile(consumer / "original.rs", consumer / "boxed.rs")
    run("git", "apply", "--no-index", "--whitespace=error", "-", cwd=consumer,
        input=gzip.decompress((HERE / "boxed-generated.patch.gz").read_bytes()))
    if generator:
        for name, options in (("original.rs", []), ("boxed.rs", ["--pbrs_opt=boxed=.cases.Envelope.meta"])):
            directory = work / ("generated-" + Path(name).stem)
            directory.mkdir()
            run("protoc", "-I", schema.parent, f"--plugin=protoc-gen-pbrs={generator.resolve()}",
                f"--pbrs_out={directory}", *options, schema)
            if (directory / "codec_cases.rs").read_bytes() != (consumer / name).read_bytes():
                raise ValueError(f"generator output differs: {name}")

    # The two held trials start from the same generated default. Keep the two nonempty windows.
    original = (consumer / "original.rs").read_text()
    window = "::pbrs::rt::Wire::ensure(wire, data).window(s, e)"
    bodies = {
        "first": "let mut child_window = || { if s == e { ::pbrs::rt::Wire::empty() } else { " + window + " } }; ",
        "narrow": "let mut child_window = || match wire { ::core::option::Option::Some(parent) => "
                  "parent.window(s, e), ::core::option::Option::None if s == e => ::pbrs::rt::Wire::empty(), "
                  "::core::option::Option::None => " + window + ", }; ",
    }
    for label, body in bodies.items():
        lines = original.splitlines(keepends=True)
        for index, line in enumerate(lines):
            if ".is_some()" in line and line.count(window) == 2 and "LazyMsg::from_validated_wire" in line:
                lines[index] = line.replace(window, "child_window()").replace("if !prevalidated {", body + "if !prevalidated {")
        (consumer / (label + ".rs")).write_text("".join(lines))

    for name, saved in (("main.rs", "consumer.rs"), ("forward.rs", "forward.rs"), ("backing.rs", "backing.rs")):
        shutil.copyfile(HERE / saved, consumer / name)
    shutil.copyfile(ref / "consumer/src/cpu.rs", consumer / "cpu.rs")
    for name in PINS["measured_inputs"]:
        checked(consumer / name, name)

    manifest = (ref / "consumer/Cargo.toml").read_text().replace("[dependencies]", '[dependencies]\nbytes = "=1.12.1"')
    for name, path in [("probe", "main.rs"), ("forward", "forward.rs"), ("backing", "backing.rs")]:
        manifest += f'\n[[bin]]\nname = "{name}"\npath = "{path}"\n'
    (consumer / "Cargo.toml").write_text(manifest)
    lock = (ref / "consumer/Cargo.lock").read_text().replace(
        'name = "owned-map-key-screen"\nversion = "0.0.0"\ndependencies = [',
        'name = "owned-map-key-screen"\nversion = "0.0.0"\ndependencies = [\n "bytes",')
    (consumer / "Cargo.lock").write_text(lock)
    return consumer


def capture_probe(bins, output, label):
    with (output / f"raw-{label}.csv").open("x", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow("run mode block case source backend iterations total_cpu_ns calls request_bytes checksum".split())
        for run_index in range(2):
            for mode, scale, count in [("counts", 512, 1), ("time", 30_000, 6)]:
                for position in range(count):
                    block = position if run_index == 0 else 5 - position
                    data = subprocess.check_output([bins / f"{label}-{mode}", str(scale), str(block)], text=True)
                    for row in csv.reader(data.splitlines()):
                        writer.writerow([run_index, mode, block, *row])


def capture_forward(bins, output):
    with (output / "forward.csv").open("x", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow("mode block route iterations cpu_ns calls bytes checksum".split())
        for mode, n, count in [("time", 1000, 10), ("counts", 32, 2)]:
            for block in range(count):
                data = run(bins / f"forward-{mode}", str(n), str(block), text=True, capture_output=True)
                for row in csv.reader(data.stdout.splitlines()):
                    writer.writerow([mode, block, *row])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="a new scratch directory")
    parser.add_argument("--repo", type=Path, default=HERE.parents[3])
    parser.add_argument("--generator", type=Path, help="also regenerate both stock profiles using this plugin and protoc")
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--include-trials", action="store_true")
    parser.add_argument("--measure", action="store_true")
    parser.add_argument("--target-dir", type=Path)
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=False)
    consumer = restore(work, args.repo.resolve(), args.generator)
    variants = {"boxed": ("original", "boxed")}
    if args.include_trials:
        variants.update(first=("original", "first"), narrow=("original", "narrow"),
                        swapped=("narrow", "original"), unchanged=("original", "original"))
    bins = work / "bin"
    bins.mkdir()
    target = args.target_dir.resolve() if args.target_dir else work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="1")
    os.sched_setaffinity(0, {args.cpu})

    def build(bin_name, label, mode):
        options = ["--features", "allocations"] if mode == "counts" else []
        run("cargo", "+1.100.0", "build", "--locked", "--offline", "--release", "--bin", bin_name,
            *options, cwd=consumer, env=env)
        binary = bins / f"{label}-{mode}"
        shutil.copy2(target / "release" / bin_name, binary)
        return binary

    for label, profiles in variants.items():
        for dest, name in zip(("base", "direct"), profiles):
            shutil.copyfile(consumer / f"{name}.rs", consumer / dest / "codec_cases.rs")
        if args.prepare_only:
            continue
        for mode in ("time", "counts"):
            run(build("probe", label, mode), "verify")
        if args.measure:
            capture_probe(bins, work, label)
    if args.prepare_only:
        return
    for mode in ("time", "counts"):
        run(build("forward", "forward", mode), "4", "0")
    if args.include_trials:
        with (work / "backing.out").open("x") as stream:
            run(build("backing", "backing", "time"), stdout=stream)
    if args.measure:
        capture_forward(bins, work)
        run(sys.executable, "-B", HERE / "report.py", "--raw", work, *(["--all"] if args.include_trials else []))


if __name__ == "__main__":
    main()
