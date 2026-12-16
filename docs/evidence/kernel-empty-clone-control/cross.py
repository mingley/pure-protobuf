"""Cross each generated clone executable over CPUs 1 and 2 at fixed batch size."""
import json
import os
from pathlib import Path
import random
from statistics import median, quantiles
import subprocess
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

SIZES = {"b1-0": 128, "b16-0": 24, "b1024-0": 4, "b1024-8": 1,
         "empty1024": 4, "split1024": 1, "draw32": 1, "unique1024": 1}
CELLS = [(build, cpu) for build in (1, 2) for cpu in (1, 2)]


def counters():
    pairs = map(str.split, Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())
    return [int(v) for k, v in pairs if "thrott" in k]


def schedule():
    rng = random.Random(2753)
    cells = CELLS.copy()
    for name, order in timing.schedule(SIZES):
        rng.shuffle(cells)
        for build, cpu in cells:
            yield name, order, build, cpu


def measure(root):
    for build in (1, 2):
        d = root / f"build-{build}"
        if (d/"bytes/data/b1024-0").read_bytes() != (d/"extras/data/empty1024").read_bytes():
            raise ValueError("duplicate input changed")
    before = counters()
    for name, order, build, cpu in schedule():
        os.sched_setaffinity(0, {cpu})
        suite = "bytes" if name.startswith("b") else "extras"
        d = root / f"build-{build}" / suite
        src = d/"data"/name
        n = SIZES[name]
        row = dict(case=name, n=n, build=build, cpu=cpu)
        for arm in order:
            if arm == "upb":
                cmd = [d/"peer", d/"desc", src]
            else:
                cmd = [d/("base" if arm == "again" else arm)/"time", src, "read"]
            result = subprocess.check_output([*cmd, str(n)], text=True)
            row[arm] = list(map(int, result.split()))
        if os.sched_getaffinity(0) != {cpu}:
            raise RuntimeError("affinity changed")
        print(json.dumps(row, separators=(",", ":")))
    after = counters()
    if len(before) < 2 or before != after:
        raise RuntimeError((before, after))
    print(json.dumps(dict(before=before, after=after)))


def replay(src):
    lines = list(map(json.loads, src.read_text().splitlines()))
    stat = lines.pop()
    if stat["before"] != stat["after"] or len(stat["before"]) < 2:
        raise ValueError("throttled")
    for row, (name, order, build, cpu) in zip(lines, schedule(), strict=True):
        if (list(row.items())[:4] != list(dict(case=name, n=SIZES[name], build=build, cpu=cpu).items())
                or list(row)[4:] != list(order)):
            raise ValueError("order or workload changed")
        for arm in order:
            total, p50, p99 = row[arm]
            if not (all(type(x) is int for x in row[arm]) and total > 0 and 0 < p50 <= p99):
                raise ValueError("invalid timing")
    print("| Case | Build | CPU | Base ns | Repeat ns | New ns | C ns | Base / new [IQR] | Repeat / new | Slower than both | C / new | ≥1.5× C |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, n in SIZES.items():
        for build, cpu in CELLS:
            sub = [r for r in lines if (r["case"], r["build"], r["cpu"]) == (name, build, cpu)]
            values = [f"{median(r[k][0] for r in sub)/(256*n):.1f}" for k in timing.ARMS]
            ratios = [f"{median(r[k][0]/r['fast'][0] for r in sub):.3f}×"
                      for k in ("base", "again", "upb")]
            lo, _, hi = quantiles((r["base"][0]/r["fast"][0] for r in sub), method="inclusive")
            ratios[0] += f" [{lo:.3f}, {hi:.3f}]"
            losses = sum(r["fast"][0] > max(r["base"][0], r["again"][0]) for r in sub)
            ratios.insert(2, f"{losses}/{len(sub)}")
            passed = sum(r["upb"][0]*2 >= r["fast"][0]*3 for r in sub)
            print(f"| {name} | {build} | {cpu} | " + " | ".join(values+ratios) + f" | {passed}/{len(sub)} |")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--pilot"]:
        SIZES = dict(list(SIZES.items())[:4])
        del sys.argv[1]
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        measure(Path(sys.argv[2]))
    elif len(sys.argv) == 2:
        replay(Path(sys.argv[1]))
    else:
        sys.exit("usage: cross.py [--pilot] [--capture] PATH")
