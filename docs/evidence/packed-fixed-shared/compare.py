"""Same logical inputs for both TestAllTypesProto3 bindings. Run from the repo root."""
import csv
import gzip
import itertools
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
# A balanced order. Each arm precedes every other arm once per block.
ORDERS = ("abcd", "bdac", "cadb", "dcba")
KEYS = ("base", "fast", "again", "prost")
CASES = list(itertools.product(("shared", "slice"),
    [(256, 1), (8191, 1), (8192, 1), (16384, 1), (1250000, 1),
     (16384, 2), (16384, 8), (65536, 8)],
    ("parse", "size", "read", "write", "edit")))


def order():
    rng = random.Random(29603)
    for block in range(2):
        days = list(itertools.product(CASES, ORDERS))
        rng.shuffle(days)
        for case, seq in days:
            for code in seq:
                yield block, case, KEYS[ord(code) - ord("a")]


def command(root, key, case, mode, equal=False):
    source, (words, runs), action = case
    role = "fast" if key == "fast" or (equal and key == "prost") else "base"
    peer = "prost" if key == "prost" else "pbrs"
    if source == "shared":
        peer += "-shared"
    return [str(root/role/f"merge.{mode}"), peer, "fixed", action, str(words), str(runs)]


def iterations(words):
    return max(16, min(16384, 8388608 // words))


def measure(root, equal=False):
    def run(key, case, mode, n):
        cmd = command(root, key, case, mode, equal)
        out = subprocess.check_output([*cmd, str(n)], text=True)
        return list(map(int, out.split(",")))

    # Calibrate outside each measurement. Equal operations per call, with
    # enough calls per process for cheap operations to exceed clock noise.
    sizes = {}
    for case in CASES:
        for k in ("base", "fast", "prost"):
            if equal:
                sizes[k, case] = iterations(case[1][0])
                continue
            n = min(8192, max(3, 2097152 // case[1][0]))
            elapsed = run(k, case, "cpu", n)[0]
            sizes[k, case] = min(32768, max(n, (n * 2500000) // max(1, elapsed)))
        sizes["again", case] = sizes["base", case]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow("block,input,words,runs,action,arm,iterations,cpu_ns,wall_ns".split(","))
    for block, case, key in order():
        n = sizes[key, case]
        cpu, wall, *mem = run(key, case, "cpu", n)
        if any(mem):
            raise ValueError("allocation meter enabled in timing run")
        writer.writerow((block, case[0], *case[1], case[2], key, n, cpu, wall))


def allocations(root):
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow("input,words,runs,action,arm,requests,bytes,peak".split(","))
    for case in CASES:
        for key in ("base", "fast", "prost"):
            cmd = command(root, key, case, "alloc")
            _, _, calls, total, peak = map(int, subprocess.check_output([*cmd, "1"]).split(b","))
            writer.writerow((case[0], *case[1], case[2], key, calls, total, peak))


def checked(root, equal=False):
    memory, rows, counts = {}, {}, {}
    with (root/"heap.csv").open() as f:
        expected = itertools.product(CASES, ("base", "fast", "prost"))
        for row, (case, arm) in zip(list(csv.reader(f))[1:], expected, strict=True):
            if row[:5] != [case[0], *map(str, case[1]), case[2], arm]:
                raise ValueError(row)
            calls, total, peak = map(int, row[5:])
            if not calls or not 0 < peak <= total:
                raise ValueError(row)
            memory[case, arm] = (calls, total, peak)
    with gzip.open(root/("equal.csv.gz" if equal else "times.csv.gz"), "rt") as f:
        for row, (block, case, arm) in zip(list(csv.reader(f))[1:], order(), strict=True):
            if row[:6] != [str(block), case[0], *map(str, case[1]), case[2], arm]:
                raise ValueError(row)
            n, cpu, wall = map(int, row[6:])
            if equal and n != iterations(case[1][0]):
                raise ValueError(row)
            key = ("base" if arm == "again" else arm, case)
            if not 0 < n <= 32768 or min(cpu, wall) <= 0 or counts.setdefault(key, n) != n:
                raise ValueError(row)
            rows.setdefault((case, arm), []).append((cpu/n, wall/n))
    return rows, memory


def report(root, equal=False):
    rows, heap = checked(root, equal)
    for source in ("shared", "slice"):
        print(f"## {source.title()} input\n")
        print("| Words / runs¹ | Action | Earlier ns | New ns | Prost ns | Earlier / new CPU | Repeat / new CPU | Prost / new CPU | Prost / new wall | ≥1.5× wall | Requested B, earlier / new / Prost |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for c in CASES:
            if c[0] != source:
                continue
            (_, (words, parts), action) = c
            base, fast, again, prost = [rows[c, k] for k in KEYS]
            def paired(x, index=0):
                return median(a[index]/b[index] for a, b in zip(x, fast, strict=True))
            ns = " | ".join(f"{median(t[0] for t in arm):,.1f}" for arm in (base, fast, prost))
            ratios = " | ".join(f"{v:.3f}×" for v in (paired(base), paired(again),
                                                          paired(prost), paired(prost, 1)))
            alloc = " / ".join(f"{heap[c, k][1]:,}" for k in ("base", "fast", "prost"))
            wins = sum(2 * a[1] >= 3 * b[1] for a, b in zip(prost, fast, strict=True))
            print(f"| {words:,} / {parts} | {action} | {ns} | {ratios} | {wins}/8 | {alloc} |")
        print("\n¹ Total words and number of equal-length wire runs.")
        if source == "shared":
            print()


if __name__ == "__main__":
    if len(sys.argv) == 1 or sys.argv[1:] == ["--equal"]:
        report(HERE, len(sys.argv) > 1)
    elif len(sys.argv) == 3 and sys.argv[1] == "equal":
        measure(Path(sys.argv[2]).resolve(), True)
    elif len(sys.argv) == 3 and sys.argv[1] in ("time", "heap"):
        (measure if sys.argv[1] == "time" else allocations)(Path(sys.argv[2]).resolve())
    else:
        sys.exit("compare.py [time|heap|equal DIRECTORY]")
