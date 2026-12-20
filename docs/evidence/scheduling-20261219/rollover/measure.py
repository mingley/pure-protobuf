"""Measure two Linux release test binaries with the same appended probe.rs.

Each invocation validates one cycle with counters, then runs uninstrumented
cycles. CPU covers the entire child lifetime including setup and validation.
The read, copy and growth columns describe the validated cycle only. The
allocator may move pages without copying, so report opaque moves separately.
"""
import argparse
import csv
import fcntl
import hashlib
import os
from pathlib import Path
import random
import subprocess
import tempfile
import time

TEST = "h2_backend::codec::framed_read::rollover_probe::measure"
CASES = [
    ("cold", 68, 0), ("pending", 68, 52), ("held", 68, 52),
    *(("released", size, 52) for size in (67, 68, 69, 16393, 65545, 1048585)),
    *(("released", 68, split) for split in (0, 1, 2, 3, 9)),
]
FIELDS = ("frames", "wire_bytes", "window", "reads", "scratch_bytes",
          "prefix_copied", "prefix_move_unknown", "grew")


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(binary, case, cycles):
    mode, width, split = case
    env = dict(os.environ, RX13_MODE=mode, RX13_WIDTH=str(width),
               RX13_SPLIT=str(split), RX13_CYCLES=str(cycles))
    cmd = [binary, "--exact", TEST, "--ignored", "--nocapture", "--test-threads=1"]
    with tempfile.TemporaryFile() as log:
        start = time.perf_counter_ns()
        with subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        elapsed = time.perf_counter_ns() - start
        log.seek(0)
        output = log.read().decode()
    rows = [line.split()[1:] for line in output.splitlines() if line.startswith("RX13 ")]
    if child.returncode or len(rows) != 1 or "1 passed" not in output:
        raise RuntimeError((binary, case, child.returncode, output))
    stats = dict(zip(FIELDS, map(int, rows[0]), strict=True))
    if stats["grew"] not in (0, 1) or stats["prefix_copied"] + stats["prefix_move_unknown"] not in (0, split):
        raise ValueError(stats)
    cpu = round((usage.ru_utime + usage.ru_stime) * 1e9)
    return dict(mode=mode, width=width, split=split, cycles=cycles, **stats,
                cpu_ns=cpu, wall_ns=elapsed, cpu_ns_frame=cpu / ((cycles + 1) * stats["frames"]),
                child_peak_kib=usage.ru_maxrss, involuntary=usage.ru_nivcsw)


def measure(args):
    binaries = {"before": args.before.resolve(), "after": args.after.resolve()}
    hashes = {arm: sha(path) for arm, path in binaries.items()}
    if hashes["before"] == hashes["after"]:
        raise ValueError("identical executables")
    os.sched_setaffinity(0, {args.cpu})
    if os.sched_getaffinity(0) != {args.cpu}:
        raise RuntimeError("failed to pin worker")
    with args.out.open("x", newline="") as output:
        writer = None
        for block in range(args.blocks):
            cases = CASES.copy()
            random.Random(1300 + block).shuffle(cases)
            for case in cases:
                # Cold starts have one frame. Rollover cycles have about 2,000.
                cycles = args.cycles * (1000 if case[0] == "cold" else 1)
                arms = list(binaries)
                if (block + CASES.index(case)) % 2:
                    arms.reverse()
                pair = []
                for order, arm in enumerate(arms):
                    row = run(binaries[arm], case, cycles)
                    pair.append((row["frames"], row["wire_bytes"], row["window"]))
                    entry = dict(block=block, order=order, arm=arm, cpu=args.cpu,
                                 sha256=hashes[arm], **row)
                    if writer is None:
                        writer = csv.DictWriter(output, entry, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(entry)
                    output.flush()
                if pair[0] != pair[1]:
                    raise RuntimeError((case, "unequal input", pair))
            print(f"block {block + 1}/{args.blocks}", flush=True)
    if hashes != {arm: sha(path) for arm, path in binaries.items()}:
        raise RuntimeError("executable changed during capture")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--cpu", required=True, type=int)
    parser.add_argument("--cycles", default=1000, type=int)
    parser.add_argument("--blocks", default=6, type=int)
    args = parser.parse_args()
    if min(args.cycles, args.blocks) < 1:
        parser.error("cycles and blocks must be positive")
    with open(os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        measure(args)
