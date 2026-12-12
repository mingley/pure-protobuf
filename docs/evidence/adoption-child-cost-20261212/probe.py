"""Replay archived data, or run from the scratch directory after build.sh."""
import argparse
import csv
import os
from collections import Counter
from itertools import permutations
from pathlib import Path
from statistics import median
from subprocess import check_output

# CPU iterations, Callgrind N, length, input fingerprint and complete read checksum.
# Input identities come from the unmodified adoption codec-inventory executable.
CASES = {
    "query.d4.v6": (12000, 128, 293, "af055fbbc4e54c32", 14413289389457652653),
    "query.d8.v6": (6000, 64, 602, "391fb03b805ccd9a", 12157741790846053537),
    "entities.n10": (1200, 16, 5626, "03549cdb3a70de54", 15247385977393515352),
    "entities.n100": (120, 4, 56398, "be31c4b2b323ee0e", 8435010447339593356),
    "sparse.v0": (48000, 256, 88, "26d150c0dda58e85", 9777144318171898183),
}
PEERS = ("lazy", "owned", "prost")
OPS = ("owned_decode", "read_all")
HEADER = ("mode block case operation peer iters wire_bytes fingerprint checksum sum "
          "cpu_ns wall_ns calls bytes instructions window init heap libc_allocs repeated from_slice").split()


def check(ok, where):
    if not ok:
        raise ValueError(f"Inconsistent sample at {where}")


def schedule():
    orders = list(permutations(PEERS))
    for mode, blocks in (("cpu", 6), ("alloc", 2), ("ir", 2)):
        for block in range(blocks):
            cases = list(CASES)
            for case in cases[block:] + cases[:block]:
                iters, n = CASES[case][:2]
                loops = {"cpu": iters, "alloc": n, "ir": (block + 1) * n}
                for op in OPS:
                    for peer in orders[block]:
                        yield mode, block, case, op, peer, loops[mode]


def profile(path):
    # In an uncompressed Callgrind trace the cost following calls= is an
    # inclusive edge. Only sum self costs, so nested calls are counted once.
    costs, calls = Counter(), Counter()
    caller = callee = ""
    edge = False
    total = None
    for line in path.read_text().splitlines():
        if line.startswith("fn="):
            caller = line[3:]
            if caller.startswith("<pbrs::lazy::Wire>::window"):
                group = "window"
            elif "pbrs::lazy::LazyMsg<" in line and "::as_deref" in line and "OnceLock" in line:
                group = "init"
            elif line[3:] in {"malloc", "free", "realloc", "calloc"}:
                group = "heap"
            else:
                group = "rest"
        elif line.startswith("cfn="):
            callee = line[4:]
        elif line.startswith("calls="):
            if callee in {"malloc", "realloc", "calloc"}:
                calls[caller] += int(line[6:].split()[0])
            edge = True
        elif line[:1].isdigit():
            _, ir = line.split()
            if not edge:
                costs[group] += int(ir)
            edge = False
        elif line.startswith("totals:"):
            total = int(line.split()[1])
    check(total and total == sum(costs.values()), path)
    repeated = sum(n for fn, n in calls.items() if fn.startswith("<pbrs::repeated::Repeated<"))
    copies = sum(n for fn, n in calls.items() if fn.startswith("<pbrs::lazy::Wire>::from_slice"))
    return total, costs["window"], costs["init"], costs["heap"], sum(calls.values()), repeated, copies


def invoke(key):
    mode, block, case, op, peer, n = key
    exe, codec = ("lazy", "prost") if peer == "prost" else (peer, "pbrs")
    binary = f"./{exe}.{'alloc' if mode == 'alloc' else 'cpu'}"
    args = [binary, f"codec.adoption.{codec}.{case}.{op}", f"{n:06}"]
    if mode == "ir":
        raw = Path(f"{peer}.{case}.{op}.{block}.out")
        args = ["valgrind", "--quiet", "--tool=callgrind", "--compress-strings=no",
                "--compress-pos=no", "--read-inline-info=yes", f"--callgrind-out-file={raw}", *args]
    row = check_output(args, text=True).strip().split(",")
    if mode == "ir":
        return [*row[:4], "", "", "", "", *profile(raw)]
    return row + [""] * 7


def throttle():
    path = Path("/sys/fs/cgroup/cpu.stat")
    if path.exists():
        stats = dict(x.split() for x in path.read_text().splitlines())
        return stats["nr_throttled"], stats["throttled_usec"]


def run():
    core = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {core})
    print(f"CPU {core}, start throttles and microseconds {throttle()}", flush=True)
    with Path("samples.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(HEADER)
        for key in schedule():
            writer.writerow([*key, *invoke(key)])
    print(f"End throttles and microseconds {throttle()}")


def replay(source):
    times, alloc, traces = {}, {}, {}
    with source.open(newline="") as f:
        rows = csv.reader(f)
        check(next(rows) == HEADER, "header")
        for key, row in zip(schedule(), rows, strict=True):
            mode, block, case, op, peer, n = key
            check(row[:6] == list(map(str, key)), key)
            _, _, length, digest, checksum = CASES[case]
            expected = checksum if op == "read_all" else 1
            check(row[6:10] == [str(length), f"fnv1a64:{digest}", str(checksum),
                                 str((n * expected) % (1 << 64))], key)
            check(len(row) == len(HEADER), key)
            cpu, wall, calls, size = row[10:14]
            cell = case, op, peer
            if mode == "cpu":
                check(int(cpu) > 0 and int(wall) > 0 and not any(row[12:]), key)
                times.setdefault(cell, []).append(int(cpu) / n)
            elif mode == "alloc":
                check(not (cpu or wall or any(row[14:])), key)
                counts = int(calls), int(size)
                check(all(x >= 0 and x % n == 0 for x in counts), key)
                per_op = tuple(x // n for x in counts)
                check(alloc.setdefault(cell, per_op) == per_op, key)
            else:
                check(not any(row[10:14]), key)
                costs = tuple(map(int, row[14:]))
                check(min(costs) >= 0 and costs[0] > sum(costs[1:4]), key)
                check(costs[4] >= sum(costs[5:]), key)
                traces.setdefault(cell, []).append(costs)

    # Reject a silently empty attribution after a compiler or symbol-name change.
    for index, name in enumerate(HEADER[15:], start=1):
        check(any(pair[1][index] > pair[0][index] for (_, op, peer), pair in traces.items()
                  if peer == "lazy" and op == "read_all"), f"missing {name} symbols")
    print("case op peer | median CPU ns | requests, bytes | Ir, window, init, heap "
          "| calls from Repeated, Wire::from_slice | Prost / peer CPU range")
    for (case, op, peer), samples in times.items():
        n = CASES[case][1]
        one, two = traces[case, op, peer]
        total, window, init, heap, libc, repeated, copies = [(b - a) / n for a, b in zip(one, two)]
        check(min(window, init, heap) >= 0 and total > window + init + heap, (case, op, peer))
        calls, size = alloc[case, op, peer]
        check(calls == libc and min(repeated, copies) >= 0 and repeated + copies <= calls,
              (case, op, peer, "allocation traces"))
        paired = [p / s for p, s in zip(times[case, op, "prost"], samples)]
        print(case, op, peer, f"| {median(samples):.1f} | {calls} {size} | "
              f"{total:.1f} {window:.1f} {init:.1f} {heap:.1f} "
              f"| {repeated:g} {copies:g} | {min(paired):.3f}–{max(paired):.3f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--run", action="store_true", help="run fresh measurements after build.sh")
    action.add_argument("--replay", type=Path, default=Path(__file__).with_name("samples.csv"))
    args = parser.parse_args()
    if args.run:
        run()
    replay(Path("samples.csv") if args.run else args.replay)
