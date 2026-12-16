"""Verify saved fixed64 samples, collect a repeat, or run extra stride controls."""
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys


VARIANTS = "chain tail index array chunks single".split()
MODES = "Generated Slots Pairs Padded Dense Contiguous Whole".split()
N = 30_000


def schedule(modes):
    for block in range(12):
        order = list(modes)
        random.Random(301 + block // 2).shuffle(order)
        if block % 2:
            order.reverse()
        for mode in order:
            yield block, mode


def jobs(controls):
    if controls:
        for size in (128, 256, 257):
            for sink in ("fresh", "reuse"):
                yield f"{size}-{sink}", "chain", size, sink, MODES[3:6] + ["Slots"]
    else:
        for name in VARIANTS:
            yield name, name, 256, "fresh", MODES if name == "chain" else MODES[1:3]


def throttled():
    return dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"]


def measure(controls):
    cpu = sorted(os.sched_getaffinity(0))
    assert len(cpu) == 1
    result = dict(start=throttled(), cpu=cpu, hashes={}, records=[], controls=controls)
    for key, variant, size, sink, modes in jobs(controls):
        exe, src = Path("clock-" + variant).resolve(), Path(f"data/f3-{size}")
        result["hashes"][variant] = hashlib.sha256(exe.read_bytes()).hexdigest()
        for block, mode in schedule(modes):
            output = subprocess.check_output([exe, src, mode, sink, str(N)])
            elapsed, total = map(int, output.split())
            assert total == N * src.stat().st_size and elapsed > 0
            result["records"].append([block, key, mode, elapsed, N])
    result["end"] = throttled()
    return result


def report(result):
    controls = result.get("controls", False)
    expected = [(i, key, mode) for key, _, _, _, modes in jobs(controls) for i, mode in schedule(modes)]
    assert [tuple(row[:3]) for row in result["records"]] == expected
    assert all(n == N and t > 0 for _, _, _, t, n in result["records"])
    assert set(result["hashes"]) == {v for _, v, *_ in jobs(controls)}
    print("CPU", result["cpu"], "new throttles", int(result["end"]) - int(result["start"]))
    for key, _, _, _, modes in jobs(controls):
        times = {(i, m): t / n for i, label, m, t, n in result["records"] if label == key}
        print(key, *(f"{m} {median(times[i, m] for i in range(12)):.1f}" for m in modes))
        for a, b in [("Slots", "Pairs"), ("Slots", "Padded"), ("Padded", "Dense"),
                     ("Dense", "Contiguous"), ("Contiguous", "Whole")]:
            if a in modes and b in modes:
                delta = [times[i, a] - times[i, b] for i in range(12)]
                print(f"  {a} minus {b} {median(delta):.1f} ns, {b} faster {sum(t > 0 for t in delta)}/12")


if __name__ == "__main__":
    path = Path(sys.argv[1])
    if len(sys.argv) > 2:
        assert sys.argv[2] in ("--measure", "--controls")
        with path.open("x") as out:
            json.dump(measure(sys.argv[2] == "--controls"), out)
    report(json.loads(path.read_text()))
