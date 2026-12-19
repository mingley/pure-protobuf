"""Reuse the Google-kernel driver's validated fixtures and role rotation."""
import csv
import hashlib
import os
import random
import runpy
import sys
from pathlib import Path
from statistics import median

output, reference, binaries, phase, *candidates = sys.argv[1:]
out, ref, bins = (Path(s).resolve(strict=True) for s in (output, reference, binaries))
assert os.sched_getaffinity(0) == {3}
assert phase in ("screen", "control", "repeat")
assert len(candidates) <= 8 if phase == "screen" else len(candidates) == (1 if phase == "control" else 3)
bench = runpy.run_path("bench/kernel/compare.py")
paths = {"base": ref / "base", "shipping": ref / "current", "upb-fast": ref / "upb-fast",
         "before": bins / "before", **{k: bins / k for k in candidates}}
assert len(paths) == len(candidates) + 4
rng = random.Random(7164)
targets = ("scan",) if phase == "screen" else ("scan", "parse", "parse_scan", "parse_edit", "encode")
work = bins / phase
work.mkdir()
os.chdir(work)
Path("table").write_bytes((ref / "table").read_bytes())
with (out / f"{phase}.sha256").open("x") as hashes:
    for role, binary in paths.items():
        for suffix in ([""] if phase == "screen" else ["", "-alloc"]):
            digest = hashlib.sha256(Path(str(binary) + suffix).read_bytes()).hexdigest()
            print(digest, role + suffix, sep="  ", file=hashes)
print("Median process CPU ns/op", *paths, flush=True)
with (out / f"{phase}.csv").open("x") as samples:
    raw = csv.writer(samples, lineterminator="\n")
    raw.writerow(["case", "operation", "block", "order", "role", "batch", "cpu_ns",
                  "batch_p50_ns", "batch_p99_ns"])
    if phase != "screen":
        counts = (out / ("alloc.csv" if phase == "control" else "repeat-alloc.csv")).open("x")
        alloc = csv.writer(counts, lineterminator="\n")
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
    for name, op, n, args in bench["batch_inputs"]():
        if op not in targets:
            continue
        if phase != "screen":
            for role, binary in paths.items():
                calls, size = map(int, bench["run_binary"](str(binary) + "-alloc", args).split())
                alloc.writerow([name, op, role, n, calls, size])
        times = {role: [] for role in paths}
        for block, order in enumerate(bench["orders"](list(paths), rng)):
            for role in order:
                cpu, p50, p99 = map(int, bench["run_binary"](paths[role], args).split())
                raw.writerow([name, op, block, "/".join(order), role, n, cpu, p50, p99])
                times[role].append(cpu / (256 * n))
        print(f"{name:18} {op:10}", *(f"{median(t):8.1f}" for t in times.values()), flush=True)
    if phase != "screen":
        counts.close()
