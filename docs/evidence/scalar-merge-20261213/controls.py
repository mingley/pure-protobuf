"""Measure bytes-only consumers independently from binaries using typed merges."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median

from report import measure

BUILDS = ("base", "trial")
CASES = [c for c in measure.CASES if not c.startswith("typed")]


def capture(cpu):
    os.sched_setaffinity(0, {cpu})
    samples = {}
    for block in range(16):
        order = CASES.copy()
        random.Random(8261 + block // 2).shuffle(order)
        for i, case in enumerate(order):
            for build in BUILDS[::1 if (i + block) % 2 else -1]:
                n, t, w, *_ = measure.sample(build, "pbrs", case, "cpu", block)
                samples.setdefault(case + "/" + build, []).append([n, int(t), int(w)])
    return samples


def report(path, second):
    if second is not None:
        first = max(os.sched_getaffinity(0))
        if second not in os.sched_getaffinity(0) - {first}:
            raise ValueError("choose another CPU")
        hashes = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                  for b in BUILDS for p in [Path(b + ".time"), Path(b + ".text")]}
        with path.open("x") as f:
            json.dump(dict(sha256=hashes, cpus={cpu: capture(cpu) for cpu in (first, second)}), f)
            f.write("\n")
    result = json.loads(path.read_text())
    if len(result["cpus"]) != 2:
        raise ValueError("expected two CPUs")
    print("bytes only, CPU and wall ns, base / trial")
    for cpu, samples in result["cpus"].items():
        for case in CASES:
            rows = [samples[case + "/" + name] for name in BUILDS]
            if any(len(s) != 16 or any(n != measure.CASES[case] or min(t, w) <= 0
                                       for n, t, w in s) for s in rows):
                raise ValueError("invalid control")
            cpu_ratio, wall_ratio = (median(a[i] / b[i] for a, b in zip(*rows)) for i in (1, 2))
            print(f"{cpu} {case:7} {cpu_ratio:.4f} {wall_ratio:.4f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=int, metavar="SECOND_CPU")
    report(Path("controls.json"), parser.parse_args().capture)
