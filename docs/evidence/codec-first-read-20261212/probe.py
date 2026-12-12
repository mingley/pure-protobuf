"""Measure and replay the generated Node proof. Python 3.10+ on Linux for capture."""
import argparse
import csv
import os
from itertools import permutations
from pathlib import Path
from statistics import median
from subprocess import check_output

PEERS = ("lazy", "owned", "prost")
ORDERS = list(permutations(PEERS))
CHECKS = {(str(n), op): n if op == "root" else n * (n + 1) // 2
          for n in (1, 4, 8) for op in ("root", "first", "warm", "full")}
CHECKS["duplicate", "full"] = 3 + 7 + 1
CHECKS["4", "forward"] = sum(bytes.fromhex("0804120a08031206080212020801"))
HEADER = "mode,block,case,stage,peer,iterations,checksum,cpu_ns,wall_ns,calls,bytes".split(",")


def schedule():
    for mode, blocks, batches in (("cpu", 6, 128), ("alloc", 2, 4)):
        for block in range(blocks):
            cases = list(CHECKS)
            for case, stage in cases[block:] + cases[:block]:
                # Use all six peer orders at each timing cell.
                for peer in ORDERS[block]:
                    yield mode, block, case, stage, peer, batches * 1024


def invoke(peer, mode, case, stage, batches):
    exe, codec = ("lazy", "prost") if peer == "prost" else (peer, "pbrs")
    return check_output([f"./{exe}.{mode}", codec, case, stage, str(batches)], text=True)


def throttled():
    path = Path("/sys/fs/cgroup/cpu.stat")
    if path.exists():
        stats = dict(line.split() for line in path.read_text().splitlines())
        return int(stats["nr_throttled"]), int(stats["throttled_usec"])
    return None


def capture(directory):
    core = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {core})
    print(f"CPU {core}, throttles and microseconds before {throttled()}")
    with (directory / "samples.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(HEADER)
        for key in schedule():
            mode, _, case, stage, peer, n = key
            line = invoke(peer, mode, case, stage, n // 1024)
            writer.writerow([*key, *line.strip().split(",")])
    with (directory / "levels.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["peer", "level", "calls", "bytes"])
        for peer in PEERS:
            for line in invoke(peer, "alloc", "8", "levels", 1).splitlines():
                writer.writerow([peer, *line.split(",")])
    print(f"Throttles and microseconds after {throttled()}")


def verify(ok, where):
    if not ok:
        raise ValueError(f"Unexpected measurement at {where}")


def replay(directory):
    timing, alloc = {}, {}
    with (directory / "samples.csv").open(newline="") as f:
        rows = csv.reader(f)
        verify(next(rows) == HEADER, "header")
        for row, key in zip(rows, schedule(), strict=True):
            verify(row[:6] == list(map(str, key)), key)
            mode, _, case, stage, peer, n = key
            checksum, cpu, wall, calls, size = row[6:]
            verify(int(checksum) == CHECKS[case, stage] * n, key)
            cell = case, stage, peer
            if mode == "cpu":
                verify(int(cpu) > 0 and int(wall) > 0 and calls == size == "", key)
                timing.setdefault(cell, []).append(int(cpu) / n)
            else:
                verify(cpu == wall == "", key)
                counts = tuple(map(int, (calls, size)))
                verify(all(x >= 0 and x % n == 0 for x in counts), key)
                per_op = tuple(x // n for x in counts)
                verify(alloc.setdefault(cell, per_op) == per_op, key)

    with (directory / "levels.csv").open(newline="") as f:
        rows = csv.reader(f)
        verify(next(rows) == ["peer", "level", "calls", "bytes"], "levels header")
        for peer in PEERS:
            trace = []
            for level in range(2, 9):
                name, index, calls, size = next(rows)
                verify((name, int(index)) == (peer, level), (peer, level))
                verify(min(int(calls), int(size)) >= 0, (peer, level))
                trace.append((int(calls), int(size)))
            verify(tuple(map(sum, zip(*trace))) == alloc["8", "first", peer], peer)
            print(f"{peer} child 2–8 requests and bytes: {trace}")
        verify(next(rows, None) is None, "extra levels")

    print("case stage | median CPU ns, requests, bytes (lazy / owned / Prost)"
          " | paired Prost CPU / pbrs CPU ranges (lazy / owned)")
    for case, stage in CHECKS:
        samples = [timing[case, stage, peer] for peer in PEERS]
        values = []
        for peer, times in zip(PEERS, samples):
            calls, size = alloc[case, stage, peer]
            values.append(f"{median(times):.2f} {calls} {size}")
        ratios = []
        for times in samples[:2]:
            paired = [p / t for p, t in zip(samples[2], times)]
            ratios.append(f"{min(paired):.3f}–{max(paired):.3f}")
        print(case, stage, "|", " / ".join(values), "|", " / ".join(ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true", help="capture in the build directory")
    parser.add_argument("--replay", type=Path, help="directory of previously captured CSVs")
    args = parser.parse_args()
    if args.run and args.replay:
        parser.error("use --run or --replay")
    if args.run:
        capture(Path.cwd())
    replay(Path.cwd() if args.run else args.replay or Path(__file__).resolve().parent)
