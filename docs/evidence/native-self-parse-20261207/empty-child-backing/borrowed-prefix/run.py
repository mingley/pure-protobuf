#!/usr/bin/env python3
"""Report or reproduce the single-field private borrowed-slice experiment."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tarfile

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "environment.json").read_text())
PROFILES = {"prefix": ("original", "prefix"), "swap": ("prefix", "original"), "unchanged": ("original", "original")}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare", type=Path, help="extract the exact runtime and generated inputs to a new directory")
    parser.add_argument("--measure", action="store_true", help="build and capture every placement, requires --prepare")
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    parser.add_argument("--target-dir", type=Path)
    parser.add_argument("--repo", type=Path, default=HERE.parents[4])
    args = parser.parse_args()
    if args.measure and not args.prepare:
        parser.error("--measure requires a new --prepare directory")

    report = runpy.run_path(str(HERE.parent / "report.py"))
    if not args.prepare:
        with tarfile.open(HERE / "observations.tar.gz") as packet:
            for label in PROFILES:
                name = f"raw-{label}.csv"
                raw = packet.extractfile(name).read()
                if digest(raw) != PINS["raw"][name]:
                    raise ValueError(f"capture digest mismatch: {name}")
                report["report_one"]("swapped" if label == "swap" else label, report["load_rows"](raw))
        return

    helper = runpy.run_path(str(HERE.parent / "replay.py"))
    helper["PINS"]["runtime_source"] = PINS["source"]
    work = args.prepare.resolve()
    work.mkdir(parents=True, exist_ok=False)
    consumer = helper["restore"](work, args.repo.resolve(), None)
    shutil.copyfile(consumer / "original.rs", consumer / "prefix.rs")
    subprocess.run(["git", "apply", "--no-index", "--whitespace=error", "-"], cwd=consumer,
                   input=gzip.decompress((HERE / "inputs.patch.gz").read_bytes()), check=True)
    for name, key in [("main.rs", "measured_consumer"), ("original.rs", "generated_baseline"),
                      ("prefix.rs", "generated_trial")]:
        if digest((consumer / name).read_bytes()) != PINS[key]:
            raise ValueError(f"consumer digest mismatch: {name}")
    bins = work / "bin"
    bins.mkdir()
    target = args.target_dir.resolve() if args.target_dir else work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="1")
    os.sched_setaffinity(0, {args.cpu})
    for label, profiles in PROFILES.items():
        for dest, source in zip(("base", "direct"), profiles):
            shutil.copyfile(consumer / f"{source}.rs", consumer / dest / "codec_cases.rs")
        if not args.measure:
            break
        for mode in ("time", "counts"):
            options = ["--features", "allocations"] if mode == "counts" else []
            subprocess.run(["cargo", "+1.100.0", "build", "--locked", "--offline", "--release", "--bin", "probe",
                            *options], cwd=consumer, env=env, check=True)
            dest = bins / f"{label}-{mode}"
            shutil.copy2(target / "release/probe", dest)
            subprocess.run([dest, "verify"], check=True)
        helper["capture_probe"](bins, work, label)


if __name__ == "__main__":
    main()
