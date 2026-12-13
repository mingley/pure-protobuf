"""Replay the two layouts and optionally export the pinned devloop/1 reports."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory

from probe import CONTROLS, SPLITS, measure, select, tails
import devloop

HERE = Path(__file__).resolve().parent
BASE = "d41a388529593e995d17430dbd58fb899bfd27ad"
OUTLINE = BASE + "+parse.rs@4e4cd55c53b3e61f12fe9d251520647b7648dbbd"


def export(folder, out):
    # The PK-19a exporter expects all pbrs wall samples in a single file.
    with TemporaryDirectory() as tmp:
        devloop.HERE = Path(tmp)
        with gzip.open(devloop.HERE / "paired.csv.gz", "wt", newline="") as csvfile:
            for group in ("known", "controls"):
                with gzip.open(folder / group / "paired.csv.gz", "rt", newline="") as src:
                    if group == "controls":
                        next(src)
                    csvfile.writelines(src)
        out.mkdir()
        measure.CASES = {**SPLITS, **CONTROLS}
        for name, revision in (("base", BASE), ("trial", OUTLINE)):
            (devloop.HERE / (name + ".json")).symlink_to(folder / (name + ".json"))
            devloop.export(out, name, revision)


def paired_cpu(path, group):
    with gzip.open(path, "rt", newline="") as f:
        samples = {(r["case"], r["peer"], r["variant"], int(r["block"])): int(r["cpu_ns"])
                   for r in csv.DictReader(f)}
    print("pbrs median CPU change (%), pairs with higher trial CPU")
    for case in measure.CASES:
        ratios = [samples[case, "pbrs", "new", i] / samples[case, "pbrs", "base", i]
                  for i in range(measure.MODES["cpu"])]
        print(case, f"{100 * (median(ratios) - 1):+.2f}", sum(x > 1 for x in ratios))
    if group != "known":
        return
    print("Prost / baseline pbrs paired CPU. Same executable, then faster Prost control")
    for case in SPLITS:
        rows = []
        for i in range(measure.MODES["cpu"]):
            base, other = (samples[case, "prost", build, i] for build in ("base", "new"))
            native = samples[case, "pbrs", "base", i]
            rows.append((base / native, min(base, other) / native))
        print(case, *(f"{median(col):.4f}" for col in zip(*rows)))


def replay(folder):
    print(folder.name, "base = pinned pbrs, new/trial = private helper")
    snapshots = [json.loads((folder / (b + ".json")).read_text()) for b in tails.BUILDS]
    hashes = {k: v for data in snapshots for k, v in data["sha256"].items()}
    if set(hashes) != {b + ext for b in tails.BUILDS for ext in (".time", ".alloc")} or len(set(hashes.values())) != 4:
        raise ValueError("need separate executables")
    print(".text bytes", *(int((folder / (b + ".text")).read_text()) for b in tails.BUILDS))
    print("case, instructions, allocation calls, bytes requested (base/trial)")
    for case in (*SPLITS, *CONTROLS):
        row = []
        for field in ("ir", "calls", "bytes"):
            values = [s[case][field] for s in snapshots]
            if min(values) < 0 or (field == "ir" and min(values) == 0):
                raise ValueError("invalid counter")
            row.append("/".join(f"{x:g}" for x in values))
        print(case, *row)
    cpus = {}
    for name in ("paired", "long"):
        for group in ("known", "controls"):
            select(group, name)
            root = folder / group
            meta = json.loads((root / (name + ".json")).read_text())
            with gzip.open(root / (name + "-tails.json.gz")) as f:
                latency = json.load(f)
            cpu = cpus.setdefault(name, meta["cpu"])
            if (cpu != meta["cpu"] or cpu != latency["cpu"] or meta["sha256"] != hashes
                    or latency["sha256"] != {b: hashes[b + ".time"] for b in tails.BUILDS}):
                raise ValueError("inconsistent timing captures")
            print(name, group, "CPU", cpu, "throttles", meta["cgroup_delta"].get("nr_throttled", "?"))
            path = root / (name + ".csv.gz")
            measure.report(path)
            paired_cpu(path, group)
            tails.report(latency, tuple(measure.CASES))
    if cpus["paired"] == cpus["long"]:
        raise ValueError("expected two CPUs")
    return cpus, set(hashes.values())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--export", type=Path, help="export the archived run for the stock comparator")
    mode.add_argument("--data", type=Path, default=HERE, help="replay a fresh capture")
    args = parser.parse_args()
    folders = (args.data / "normal", args.data / "shuffled")
    a, b = map(replay, folders)
    if a[0] != b[0] or a[1] & b[1]:
        raise ValueError("check the CPUs and distinct layouts")
    if args.export:
        args.export.mkdir()
        for folder in folders:
            export(folder, args.export / folder.name)
