"""Reuse the PK-18a loader, clocks and counting protocol with paired schemas."""
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "descriptor-cache-20261212"))
import loads

# Configure before report builds its scenario list. Each tuple specifies
# the expected descriptor, lookups per hit batch and fresh pools per batch.
loads.SCHEMAS = {
    "person": ("example.Person", 20000, 500),
    "person-src": ("example.Person", 10000, 240),
    "api": ("google.protobuf.Api", 4000, 120),
    "api-src": ("google.protobuf.Api", 400, 30),
    "descriptor": ("google.protobuf.FileDescriptorSet", 1000, 24),
    "descriptor-src": ("google.protobuf.FileDescriptorSet", 128, 6),
}
import report


def profile(label):
    results = []
    for schema, mode in report.CASES:
        raw = subprocess.check_output(loads.command(label, "alloc", schema, mode, 1))
        counts = None if mode.endswith("cold") else loads.instructions(label, schema, mode)
        results.append([schema, mode, counts, *map(int, raw.split(b","))])
    with Path(label + ".json").open("x") as f:
        json.dump(results, f)
        f.write("\n")


def measure_tails():
    out = []
    for i in range(4):
        order = ("collision", "peer")
        for schema, (name, _, _) in loads.SCHEMAS.items():
            for mode in (order if i % 2 == 0 else order[::-1]):
                raw = subprocess.check_output(["target/release/latency", schema + ".fds", name, mode])
                out.append([schema, mode, *map(int, raw.split(b","))])
    with Path("tails.json").open("x") as f:
        json.dump(out, f)
        f.write("\n")


def short_controls(folder, capture):
    cases = [("person", "hit"), ("person-src", "hit"), ("person", "cold"), ("api", "cold")]
    path = folder / "controls.json"
    if capture:
        original = report.CASES, report.ROUNDS
        try:
            report.CASES, report.ROUNDS = cases, 120
            report.capture(path)
        finally:
            report.CASES, report.ROUNDS = original
    print("Short repeats, 120 pairs, CPU/elapsed before/after and control/before")
    for case, (schema, mode, rows) in zip(cases, json.loads(path.read_text()), strict=True):
        if case != (schema, mode) or len(rows) != 120 or any(set(r) != set(report.LABELS) for r in rows):
            raise ValueError(case)
        if any(len(t) != 2 or min(t) <= 0 for r in rows for t in r.values()):
            raise ValueError(case)
        print(*case, *(round(median(r[x][k] / r[y][k] for r in rows), 4)
                       for x, y in (("base", "trial"), ("control", "base")) for k in (0, 1)))


def show(folder):
    def read(name):
        return json.loads((folder / (name + ".json")).read_text())

    def instructions(data):
        n, start, end = data
        if not (n > 0 and end > start > 0):
            raise ValueError(data)
        return (end - start) / n

    print("Schema, operation, median (CPU, elapsed) ns, paired before/after and control/before, "
          "instructions and (requests, requested, net) bytes")
    for case, a, b, record in zip(report.CASES, read("base"), read("trial"), read("samples"), strict=True):
        if any(tuple(row[:2]) != case for row in (a, b, record)):
            raise ValueError(case)
        schema, mode = case
        n = report.batch(*case)
        rows = record[2]
        peer = mode.startswith("peer")
        labels = ("peer",) if peer else report.LABELS
        if len(rows) != report.ROUNDS or any(set(row) != set(labels) for row in rows):
            raise ValueError(case)
        if any(len(t) != 2 or min(t) <= 0 for row in rows for t in row.values()):
            raise ValueError(case)

        def ratio(x, y):
            return tuple(round(median(r[x][k] / r[y][k] for r in rows), 4) for k in (0, 1))

        times = [tuple(round(median(r[x][k] for r in rows) / n, 2) for k in (0, 1)) for x in labels[:2]]
        pairs = [] if peer else [ratio("base", "trial"), ratio("control", "base")]
        costs = []
        if not mode.endswith("cold"):
            before, after = instructions(a[2]), instructions(b[2])
            costs = [before, after, f"{100 * (after / before - 1):+.2f}%"]
        allocations = []
        for row in (a, b):
            calls, requested, returned = row[3:]
            if min(calls, requested, returned) < 0 or requested < returned:
                raise ValueError(row)
            allocations.append((calls, requested, requested - returned))
        print(*case, *times, *pairs, *costs, *allocations)

    tails = read("tails")
    print("Fresh loads, median p50, median p99 and p99 range (ns)")
    for schema in loads.SCHEMAS:
        for mode in ("collision", "peer"):
            runs = [row for row in tails if row[:2] == [schema, mode]]
            if len(runs) != 4 or any(n != 1024 or not 0 < p50 <= p99 for _, _, n, p50, p99 in runs):
                raise ValueError(runs)
            p99s = [row[4] for row in runs]
            print(schema, mode, median(r[3] for r in runs), median(p99s), min(p99s), max(p99s))


if __name__ == "__main__":
    args = sys.argv[1:]
    if not args:
        show(Path(__file__).resolve().parent)
        short_controls(Path(__file__).resolve().parent, False)
    elif args in (["profile", "base"], ["profile", "trial"]):
        profile(args[1])
    elif args == ["capture"]:
        report.capture(Path("samples.json"))
        measure_tails()
        show(Path.cwd())
        short_controls(Path.cwd(), True)
    else:
        raise SystemExit("expected no arguments, 'profile base', 'profile trial' or 'capture'")
