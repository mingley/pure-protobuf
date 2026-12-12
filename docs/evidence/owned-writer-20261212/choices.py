"""Compare the native APIs on the same generated Id messages."""
import argparse
from hashlib import sha256
from itertools import permutations
import json
import os
from pathlib import Path
import re
from statistics import median
from subprocess import check_output
from tempfile import TemporaryDirectory

APIS = ("direct", "sized", "reuse")
PEERS = ("pbrs", "prost")
# The mixed input permutes 0..1024 and uses its residue mod 10 as width minus one.
BYTES = {"one": 2048, "three": 4096, "ten": 11264, "mix": sum(2 + i % 10 for i in range(1024))}
COUNT = 600 * 1024


def blocks(cpus):
    if len(cpus) != 3:
        raise ValueError("expected three logical CPUs")
    shapes = list(BYTES)
    for cpu in cpus:
        for i, order in enumerate(permutations(APIS)):
            for shape in shapes[i % 4:] + shapes[:i % 4]:
                for op in order:
                    yield cpu, op, shape, PEERS if i % 2 == 0 else PEERS[::-1]


def hashes():
    return {mode: sha256(Path("choices." + mode).read_bytes()).hexdigest()
            for mode in ("cpu", "alloc")}


def capture():
    data = dict(binaries=hashes(), times=[], costs=[])
    for cpu, op, shape, order in blocks(sorted(os.sched_getaffinity(0))[-3:]):
        os.sched_setaffinity(0, {cpu})
        row = {}
        for peer in order:
            line = check_output(["./choices.cpu", peer, op, shape, str(COUNT)], text=True)
            row[peer] = list(map(int, line.split(",")[:2]))
        data["times"].append([cpu, op, shape, row])
    with TemporaryDirectory() as directory:
        trace = Path(directory) / "profile"
        for op in APIS:
            for shape in BYTES:
                for peer in PEERS:
                    args = [peer, op, shape]
                    alloc = [check_output(["./choices.alloc", *args, "1024"], text=True)
                             for _ in range(2)]
                    totals = []
                    for n in ("1024", "2048"):
                        check_output(["valgrind", "--quiet", "--tool=callgrind",
                                      f"--callgrind-out-file={trace}", "./choices.cpu", *args, n])
                        total, = [int(x.split()[1]) for x in trace.read_text().splitlines()
                                  if x.startswith("totals:")]
                        totals.append(total)
                    counts = [list(map(int, x.strip().split(",")[2:])) for x in alloc]
                    data["costs"].append([op, shape, peer, totals, counts])
    if hashes() != data["binaries"]:
        raise ValueError("executables changed during capture")
    return data


def report(data):
    if set(data["binaries"]) != {"cpu", "alloc"} or any(
            not re.fullmatch("[0-9a-f]{64}", v) for v in data["binaries"].values()):
        raise ValueError("invalid executable hashes")
    cpus = sorted({r[0] for r in data["times"]})
    for row, (cpu, op, shape, peers) in zip(data["times"], blocks(cpus), strict=True):
        if row[:3] != [cpu, op, shape] or tuple(row[3]) != peers or any(
                len(pair) != 2 or min(pair) <= 0 for pair in row[3].values()):
            raise ValueError("invalid or reordered timing")
    expected = [(op, s, p) for op in APIS for s in BYTES for p in PEERS]
    costs = {}
    for row, case in zip(data["costs"], expected, strict=True):
        op, shape, peer, (lo, hi), counts = row
        alloc = [0, 0] if op == "reuse" else [1024, BYTES[shape]]
        if (op, shape, peer) != case or counts != [alloc, alloc] or not 0 < lo < hi:
            raise ValueError(f"unexpected instructions or allocations for {case}")
        costs[case] = (hi - lo) / 1024
    print("API width | CPU ns, wall ns, instructions (pbrs then Prost) | paired speedup, wins, 3x")
    for op in APIS:
        for shape in BYTES:
            pairs = [t for _, k, s, t in data["times"] if k == op and s == shape]
            ratios = [t["prost"][0] / t["pbrs"][0] for t in pairs]
            values = [median(t[p][i] / COUNT for t in pairs) for i in (0, 1) for p in PEERS]
            values += [costs[op, shape, p] for p in PEERS]
            print(op, shape, *(f"{x:.2f}" for x in values), f"{median(ratios):.3f}",
                  sum(r > 1 for r in ratios), sum(r >= 3 for r in ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("choices.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(Path(__file__).with_suffix(".json").read_text())
    report(data)
