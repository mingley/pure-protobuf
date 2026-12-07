#!/usr/bin/env python3
"""Rebuild and compare the sparse-fixed control and slot-write candidate on Linux."""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent
SHAPES = ("wide_near", "wide_oneof", "sparse_high_tag")


def check_output(command):
    return subprocess.check_output(command, text=True).strip()


def build(crate, output, arm):
    output.mkdir()
    generated = output / "src"
    generated.mkdir()
    subprocess.run(["protoc", f"-I{ROOT}", f"--rust_out={generated}",
                    "--rust_opt=experimental-codegen=enabled,kernel=upb", ROOT / "wide.proto"], check=True)
    shutil.copyfile(ROOT / "guard.rs", generated / "main.rs")
    name = "slot-wide-control"
    (output / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2021"\n[workspace]\n'
        f'[dependencies]\nprotobuf={{package="pbrs",path={json.dumps(str(crate.resolve()))}}}\nlibc="=0.2.191"\n')
    shutil.copyfile(ROOT / "guard.lock", output / "Cargo.lock")
    lines = check_output(["cargo", "build", "--release", "--locked", "-j1", "--manifest-path", output / "Cargo.toml",
                          "--message-format=json-render-diagnostics"])
    messages = map(json.loads, lines.splitlines())
    binary, = (Path(m["executable"]) for m in messages if m["reason"] == "compiler-artifact"
               and m["target"]["name"] == name and m["executable"])
    frozen = output / f"{arm}-wide"
    shutil.copy2(binary, frozen)
    subprocess.run([frozen], check=True)
    return frozen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, help="checkout including the sparse-field fix")
    parser.add_argument("--candidate", type=Path, help="same checkout plus candidate.patch")
    parser.add_argument("--output", type=Path, required=True, help="new directory")
    parser.add_argument("--cpu", type=int, required=True, help="Linux logical CPU for the timed processes")
    parser.add_argument("--binaries", type=Path, nargs=2, metavar=("BASE", "CANDIDATE"),
                        help="use two prebuilt guard binaries, in baseline then candidate order")
    args = parser.parse_args()
    if args.binaries:
        if args.baseline or args.candidate:
            parser.error("supply either both source paths or two prebuilt binaries")
    elif not args.baseline or not args.candidate:
        parser.error("source builds require both --baseline and --candidate")
    if not args.binaries and check_output(["protoc", "--version"]) != "libprotoc 35.1":
        raise ValueError("requires protoc 35.1")
    output = args.output.resolve()
    output.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(output / "target"))
    if args.binaries:
        bins = dict(zip(("base", "candidate"), (p.resolve() for p in args.binaries)))
        for binary in bins.values():
            subprocess.run([binary], check=True)
    else:
        bins = {arm: build(crate, output / arm, arm) for arm, crate in
                (("base", args.baseline), ("candidate", args.candidate))}
    os.sched_setaffinity(0, {args.cpu})
    stats = Path("/sys/fs/cgroup/cpu.stat")
    (output / "cgroup-before.txt").write_text(stats.read_text())
    with (output / "timings.csv").open("w", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["block", "position", "shape", "order", "arm", "iterations", "cpu_ns"])
        for block in range(16):
            for position in range(len(SHAPES)):
                index = (block + position) % len(SHAPES)
                shape = SHAPES[index]
                arms = ("base", "candidate") if (block + index) % 2 == 0 else ("candidate", "base")
                for order, arm in enumerate(arms):
                    iterations, cpu_ns = check_output([bins[arm], shape]).split(",")
                    if int(iterations) != 80000 or int(cpu_ns) <= 0:
                        raise ValueError(f"invalid result from {arm} on {shape}")
                    writer.writerow([block, position, shape, order, arm, iterations, cpu_ns])
    (output / "cgroup-after.txt").write_text(stats.read_text())


if __name__ == "__main__":
    main()
