"""Run the normal clone drivers on a subset that fits the unmodified C buffer."""
import json
import os
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

SIZES = {case: 1 for case in ("unique1024", "split1024", "draw32", "same1024", "empty1024",
                               "pairs1024", "labels16", "unique_mixed", "width1", "width2",
                               "width4", "width7", "width9", "width12", "width16")}


def throttles():
    return [line for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines() if "thrott" in line]


def measure(root):
    before = throttles()
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("select one CPU")
    for case in SIZES:
        if (root/"data"/case).stat().st_size >= 32768:
            raise ValueError(case)
    timing.SIZES = SIZES
    timing.measure(root)
    after = throttles()
    print(before, after, file=sys.stderr)
    if len(before) < 2 or before != after:
        raise ValueError("throttling changed")


def report(root):
    print("| Case | Base ns | Repeat ns | Trial ns | C ns | Base / trial | Repeat / trial | C / trial | Faster than both | ≥1.5× C |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    rows = timing.read(root, SIZES)
    for name in SIZES:
        group = [r for r in rows if r["case"] == name]
        values = [f"{median(r[k][0] for r in group)/256:,.1f}" for k in timing.ARMS]
        paired = [f"{median(r[k][0]/r['fast'][0] for r in group):.3f}×" for k in ("base", "again", "upb")]
        wins = sum(r["fast"][0] < min(r["base"][0], r["again"][0]) for r in group)
        passed = sum(3*r["fast"][0] <= 2*r["upb"][0] for r in group)
        print(f"| {name} | "+" | ".join(values+paired)+f" | {wins}/24 | {passed}/24 |")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        measure(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]))
