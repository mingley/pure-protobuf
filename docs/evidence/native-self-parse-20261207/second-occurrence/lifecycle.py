#!/usr/bin/env python3
"""Report the archived lifecycle observations, or replay them in the prepared second-occurrence scratch."""
import argparse
import csv
import gzip
import json
import os
import shutil
import statistics
import subprocess
from collections import defaultdict
from pathlib import Path


HERE = Path(__file__).resolve().parent
ORDER = (("frozen", "base"), ("frozen", "new"), ("stage", "base"), ("stage", "new"))
COLUMNS = ("block", "position", "suite", "variant", "stage", "iterations", "cpu_ns")


def build(work):
    from replay import BASE_RUNTIME, NEW_RUNTIME, digest

    runtime = work / "source/src/lazy.rs"
    original = runtime.read_bytes()
    assert digest(original) in (BASE_RUNTIME, NEW_RUNTIME)
    old = b"            let _ = inner.parsed.set(m);"
    new = b"            inner.parsed = crate::rt::MemoCell::from(m);"
    baseline = original if digest(original) == BASE_RUNTIME else original.replace(new, old)
    candidate = baseline.replace(old, new)
    assert digest(baseline) == BASE_RUNTIME and digest(candidate) == NEW_RUNTIME
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0", TMPDIR=str(work / "tmp"))
    env.setdefault("CARGO_BUILD_JOBS", "2")
    shutil.copyfile(HERE / "lifecycle.rs", work / "probe/examples/lifecycle.rs")
    try:
        for name, source in (("base", baseline), ("new", candidate)):
            runtime.write_bytes(source)
            subprocess.run(["cargo", "+1.100.0", "build", "--release", "--locked", "--offline",
                            "--example", "lifecycle"], cwd=work / "probe", env=env, check=True)
            binary = work / "bin" / f"lifecycle-{name}"
            shutil.copy2(target / "release/examples/lifecycle", binary)
            subprocess.run([binary], check=True)
    finally:
        runtime.write_bytes(original)


def capture(work, cpu):
    raw = work / "lifecycle.tsv.gz"
    stats = Path("/sys/fs/cgroup/cpu.stat")
    before = stats.read_text() if stats.is_file() else None
    with gzip.open(raw, "xt") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(COLUMNS)
        for block in range(8):
            shift = block % len(ORDER)
            sequence = ORDER[shift:] + ORDER[:shift]
            if block >= 4:
                sequence = sequence[::-1]
            for position, (suite, variant) in enumerate(sequence):
                if suite == "frozen":
                    arm = "base" if variant == "base" else "final"
                    command = [work / "bin" / f"{arm}-time", "pbrs", "20000"]
                else:
                    command = [work / "bin" / f"lifecycle-{variant}", "48000"]
                listing = subprocess.check_output(["taskset", "-c", str(cpu), *command], text=True)
                lines = listing.splitlines()
                assert len(lines) == (30 if suite == "frozen" else 37)
                for line in lines:
                    fields = line.split("\t")
                    values = (fields[0], fields[4], fields[5]) if suite == "frozen" else fields
                    writer.writerow((block, position, suite, variant, *values))
    after = stats.read_text() if stats.is_file() else None
    (work / "lifecycle.cpu.json").write_text(json.dumps({"before": before, "after": after}) + "\n")
    return raw


def report(path):
    observations = defaultdict(dict)
    with gzip.open(path, "rt") as source:
        for row in csv.DictReader(source, delimiter="\t"):
            key = row["suite"], row["stage"], row["variant"]
            observations[key][int(row["block"])] = int(row["cpu_ns"]) / int(row["iterations"])
    print("suite\tstage\tbase ns\texperiment ns\tpaired %\tfaster/8")
    for suite, stage in dict.fromkeys((suite, stage) for suite, stage, _ in observations):
        baseline = observations[suite, stage, "base"]
        candidate = observations[suite, stage, "new"]
        assert baseline.keys() == candidate.keys() == set(range(8))
        ratios = [candidate[block] / baseline[block] - 1 for block in baseline]
        print(f"{suite}\t{stage}\t{statistics.median(baseline.values()):.2f}\t"
              f"{statistics.median(candidate.values()):.2f}\t{100 * statistics.median(ratios):+.1f}\t"
              f"{sum(change < 0 for change in ratios)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, help="scratch already prepared by replay.py --build-only")
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--build-only", action="store_true")
    args = parser.parse_args()
    if not args.work:
        report(HERE / "lifecycle.tsv.gz")
        return
    work = args.work.resolve()
    build(work)
    if not args.build_only:
        report(capture(work, args.cpu))


if __name__ == "__main__":
    main()
