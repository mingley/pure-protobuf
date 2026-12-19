"""One balanced CPU 3 screen using bench/kernel's checked fixtures and timing loop."""
import csv
import hashlib
import os
import random
import runpy
import sys
from pathlib import Path
from statistics import median

out, ref = (Path(p).resolve(strict=True) for p in sys.argv[1:])
assert os.sched_getaffinity(0) == {3}
bench = runpy.run_path(str(out / "tree/bench/kernel/compare.py"))
binaries = {
    "before": out / "before",
    "cursor": out / "cursor",
    "shipping": ref / "current",
    "base": ref / "base",
    "upb-fast": ref / "upb-fast",
}
assert (ref / "versions.txt").read_text().splitlines()[0].startswith("3d7b081a")
os.chdir(out)
with Path("binaries.sha256").open("x") as hashes:
    for role, path in binaries.items():
        for suffix in ["", "-alloc"]:
            digest = hashlib.sha256(Path(str(path) + suffix).read_bytes()).hexdigest()
            print(digest, role + suffix, sep="  ", file=hashes)
Path("table").write_bytes((ref / "table").read_bytes())
rng = random.Random(7164)
print("CPU ns/op", *binaries, flush=True)
with Path("raw.csv").open("x") as raw, Path("alloc.csv").open("x") as counts:
    samples = csv.writer(raw, lineterminator="\n")
    alloc = csv.writer(counts, lineterminator="\n")
    samples.writerow(["case", "operation", "block", "order", "role", "batch",
                      "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
    alloc.writerow(["case", "operation", "role", "batch", "calls", "requested_bytes"])
    for name, op, n, args in bench["batch_inputs"]():
        if op not in ("parse", "parse_edit", "parse_scan", "scan", "encode"):
            continue
        for role, path in binaries.items():
            calls, size = map(int, bench["run_binary"](str(path) + "-alloc", args).split())
            alloc.writerow([name, op, role, n, calls, size])
        times = {role: [] for role in binaries}
        for block, order in enumerate(bench["orders"](list(binaries), rng)):
            for role in order:
                sample = bench["run_binary"](binaries[role], args)
                cpu, p50, p99 = map(int, sample.split())
                samples.writerow([name, op, block, "/".join(order), role, n, cpu, p50, p99])
                times[role].append(cpu / (256 * n))
        print(f"{name:18} {op:10}", *(f"{median(t):8.1f}" for t in times.values()), flush=True)
