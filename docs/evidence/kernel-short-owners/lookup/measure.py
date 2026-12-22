"""UK-07av and UK-07aw. Keep the stock checked corpus, batch counts, argv[0] and balanced rotations."""
import csv
from datetime import datetime, timezone
import gzip
import os
from pathlib import Path
import random
import runpy
from statistics import median
import sys

if not __debug__:
    raise RuntimeError("run with assertions enabled")
build, peers, target, trial = sys.argv[1:]
assert trial in ("payload", "one")
phase = "screen"
assert os.sched_getaffinity(0) == {3}
out, ref, results = (Path(p).resolve(strict=True) for p in (build, peers, target))
bench = runpy.run_path(str(out / "tree/bench/kernel/compare.py"))
stored = results / phase
stored.mkdir()
work = out / phase
work.mkdir()
os.chdir(work)
for filename in ("records.pb", "table"):
    Path(filename).symlink_to(ref / filename)
rng = random.Random(7164)
roles = ["base", "repeat", "lookup", trial, "upb", "upb-fast"]
print("Median CPU ns/op", *roles, flush=True)
with (stored / "timing.txt").open("x") as timeline:
    print(datetime.now(timezone.utc).isoformat(), phase, *roles, file=timeline, flush=True)
    with gzip.open(stored / "raw.csv.gz", "xt") as raw, gzip.open(stored / "alloc.csv.gz", "xt") as counts:
        samples = csv.writer(raw, lineterminator="\n")
        alloc = csv.writer(counts, lineterminator="\n")
        samples.writerow(["case", "operation", "block", "order", "role", "batch",
                          "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
        paths = {r: ref / r if r.startswith("upb") else
                 out / "bin" / ("records-" + ("base" if r == "repeat" else r)) for r in roles}
        assert paths["base"] == paths["repeat"]
        for name, op, n, args in bench["record_inputs"]():
            if op not in ("parse", "parse_read", "clone", "clone_read"):
                continue
            for role, program in paths.items():
                calls, size = map(int, bench["run_binary"](str(program) + "-alloc", args).split())
                alloc.writerow([name, op, role, n, calls, size])
            times = {role: [] for role in roles}
            for block, order in enumerate(bench["orders"](roles, rng)):
                for role in order:
                    cpu, p50, p99 = map(int, bench["run_binary"](paths[role], args).split())
                    samples.writerow([name, op, block, "/".join(order), role, n, cpu, p50, p99])
                    times[role].append(cpu / (256 * n))
            print(f"{name:18} {op:10}", *(f"{median(t):8.2f}" for t in times.values()), flush=True)
    print(datetime.now(timezone.utc).isoformat(), file=timeline)
