"""CL-09p. Compare two guarded local handoffs. No RPC or network traffic."""
import argparse
from bisect import bisect_right
import datetime
import gzip
import hashlib
import json
from pathlib import Path
import platform
import re
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
CONTROL = HERE.parent / "cl-09o"
sys.path.insert(0, str(CONTROL))
from probe import CGROUP, N, SEED, STEP, WARM, check, cpus, schedule, sha, throttled, topology
from report import prior

GUARD = 80_000
QUEUE_SOURCE = "a85142b047eb2145b7b7b1e60b12cc5bc1927bd0e31c7c55588c01ffa7a609f3"
WORKLOAD = dict(step_ns=STEP, guard_ns=GUARD, measured=N, warm=WARM, slots=64, seed=SEED)


def order():
    # Reuse the CL-09o rotation. All three labels use the guard this time.
    for block, label in schedule():
        yield block, "queue" if label == "guard" else label


def sources():
    # Restore the unified diff marker on blank context lines for hashing.
    diff = (HERE / "queue.patch").read_bytes().replace(b"\n\n", b"\n \n")
    return dict(control=sha(CONTROL / "admit.rs"), patch=hashlib.sha256(diff).hexdigest(),
                queue=QUEUE_SOURCE, harness=sha(CONTROL / "probe.py"))


def capture(work, sender, receiver):
    check(sha(work / "queue.rs") == QUEUE_SOURCE, "wrong queue source")
    cores = [sender, receiver]
    root = Path("/sys/devices/system/cpu")
    meta = dict(workload=WORKLOAD, sources=sources(),
                binaries={name: sha(work / name) for name in ("base", "queue")},
                utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                system=platform.platform(), sender=sender, receiver=receiver,
                cpu_model=next(l.split(":", 1)[1].strip() for l in
                               Path("/proc/cpuinfo").read_text().splitlines() if l.startswith("model name")),
                cpuset=(CGROUP / "cpuset.cpus.effective").read_text().strip(),
                cpu_max=(CGROUP / "cpu.max").read_text().strip(),
                isolated=(root / "isolated").read_text().strip(),
                nohz_full=(root / "nohz_full").read_text().strip(),
                siblings=[(root / f"cpu{cpu}/topology/thread_siblings_list").read_text().strip()
                          for cpu in cores],
                slack_ns=int(Path("/proc/self/timerslack_ns").read_text()))
    topology(meta)
    rows = []
    with (work / "windows.jsonl").open("x") as log:
        print(json.dumps(meta), file=log, flush=True)
        for block, role in order():
            name = "queue" if role == "queue" else "base"
            cmd = [work / name, "guard", str(sender), str(receiver)]
            before = throttled()
            raw = subprocess.check_output(cmd, timeout=10)
            row = dict(block=block, role=role, before=before, after=throttled(),
                       sha256=hashlib.sha256(raw).hexdigest(), data=raw.decode())
            rows.append(row)
            print(json.dumps(row), file=log, flush=True)
            print(block + 1, role, raw.splitlines()[0].decode(), flush=True)
    for name, digest in meta["binaries"].items():
        check(sha(work / name) == digest, "executable changed")
    return meta, rows


def parse(data, role):
    header, *rows = data.splitlines()
    cpu, sender, receiver, *counts = map(int, header.split())
    check(min(sender, receiver) > 0 and sender + receiver <= cpu, "CPU accounting")
    check(len(rows) == WARM + N, "incomplete window")
    timer, submit, admit = zip(*(map(int, line.split()) for line in rows), strict=True)
    rejects = admit.count(-1)
    if role == "queue":
        check(counts == [rejects], "missing or unreported rejection")
    else:
        check(not counts and not rejects, "incomplete control")
    last = 0
    for i, (t, s, a) in enumerate(zip(timer, submit, admit, strict=True)):
        check(0 <= t <= s + GUARD and s >= 0, "timer or submission timestamp")
        if a != -1:
            check(a >= s and i * STEP + a >= last, "admission timestamp")
            last = i * STEP + a
    for stamps in (timer, submit):
        check(all(a <= b + STEP for a, b in zip(stamps, stamps[1:])), "reversed timestamp")
    return (cpu, sender, receiver), submit[WARM:], admit[WARM:], admit[:WARM].count(-1)


def validate(meta, rows):
    check(meta["sources"] == sources() and meta["workload"] == WORKLOAD, "source or workload")
    binaries = meta["binaries"]
    check(set(binaries) == {"base", "queue"} and len(set(binaries.values())) == 2 and
          all(re.fullmatch("[a-f0-9]{64}", digest) for digest in binaries.values()), "binaries")
    topology(meta)
    check(len({r["sha256"] for r in rows}) == len(rows), "duplicate window")
    prev = 0
    parsed = {}
    for r, key in zip(rows, order(), strict=True):
        check((r["block"], r["role"]) == key, "schedule")
        check(type(r["before"]) is type(r["after"]) is int and
              prev <= r["before"] <= r["after"], "throttle counters")
        prev = r["after"]
        check(hashlib.sha256(r["data"].encode()).hexdigest() == r["sha256"], "samples changed")
        parsed[key] = parse(r["data"], r["role"])
    return parsed


def stats(submit, admit, budget):
    # One tenth of RPC p50, compared in integer nanoseconds before rounding.
    accepted = [a for a in admit if a >= 0]
    handoff = [a - s for s, a in zip(submit, admit, strict=True) if a >= 0]
    missed = len(admit) - len(accepted)
    delays = [sum(x * 10 > budget for x in times) for times in (submit, handoff, accepted)]
    ticks = [sum(x >= STEP for x in times) for times in (submit, accepted)]
    s = sorted(submit)
    a = sorted(accepted)
    # Withhold tails if fewer than 10,000 offers reached the receiver.
    latency = [s[4999], s[9899]] + ([None] * 3 if missed else
                                    [sorted(handoff)[9899], a[4999], a[9899]])
    return latency, [missed] + delays + ticks


def longest_gap(submit, admit):
    # Count submit timestamps in (last admission, next admission]. This is
    # not a queue occupancy measurement. An offer may be in transit.
    recv = [i * STEP + lag for i, lag in enumerate(admit) if lag >= 0]
    if len(recv) < 2:
        return None
    start, end = max(zip(recv, recv[1:]), key=lambda pair: pair[1] - pair[0])
    sent = [i * STEP + lag for i, lag in enumerate(submit)]
    lo, hi = bisect_right(sent, start), bisect_right(sent, end)
    return end - start, hi - lo, admit[lo:hi].count(-1)


def summarize(meta, rows):
    parsed = validate(meta, rows)
    budgets = prior(HERE.parent / "cl-09m/rows.jsonl")
    cores = {meta["sender"], meta["receiver"]}
    isolated = cpus(meta["isolated"]) if meta["isolated"] else set()
    print(f"Diagnostic only. CPUs {sorted(cores)}, both listed as isolated: {cores <= isolated}.")
    print(f"{N * len(rows):,} measured offers, {WARM * len(rows)} warmups, "
          f"{sum(r['after'] - r['before'] for r in rows)} throttle events during windows.")
    print(f"Historical budget {min(budgets)/10000:.4f}–{max(budgets)/10000:.4f} µs.")
    print("Lags and CPU per offer in µs. CPU includes warmups.")
    print("| Block | Arm | Submit p50 | p99 | Handoff p99 | Admit p50 | p99 | Process | Sender | Receiver |")
    print("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    values, counts = {}, {}
    for key, (cpu, submit, admit, warm_reject) in parsed.items():
        block, role = key
        lags, late = stats(submit, admit, max(budgets))
        values[key] = lags + [v / (N + WARM) for v in cpu]
        counts[key] = [warm_reject] + late
        fields = [str(block + 1), role] + ["—" if v is None else f"{v/1000:.2f}" for v in values[key]]
        print("| " + " | ".join(fields) + " |")
    print("Block, arm, warmup rejects, rejects, over widest budget (submit, handoff alone, "
          "admit), ≥1 tick late (submit, admit)")
    for (block, role), cnt in counts.items():
        print(block + 1, role, *cnt)
    for arm in ("base", "repeat", "queue"):
        print(arm, "totals", *map(sum, zip(*(counts[i, arm] for i in range(3)), strict=True)))
    print("Longest interval between admissions (ns), submissions and rejections in that interval")
    for (block, role), (_, submit, admit, _) in parsed.items():
        print(block + 1, role, longest_gap(submit, admit))
    for j, metric in [(1, "submit p99"), (2, "handoff p99"), (4, "admission p99"), (5, "process CPU")]:
        for arm in ("repeat", "queue"):
            pairs = [(values[i, arm][j], values[i, "base"][j]) for i in range(3)]
            if all(x is not None and y for x, y in pairs):
                ratios = [x / y for x, y in pairs]
                print(f"{metric} {arm}/base {min(ratios):.3f}–{max(ratios):.3f}, median {median(ratios):.3f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=Path, default=HERE / "raw.json.gz")
    parser.add_argument("--capture", type=Path, help="directory containing base, queue and queue.rs")
    parser.add_argument("--sender", type=int)
    parser.add_argument("--receiver", type=int)
    args = parser.parse_args()
    if args.capture:
        check(not args.archive.exists(), "archive already exists")
        check(None not in (args.sender, args.receiver), "set --sender and --receiver")
        saved = capture(args.capture, args.sender, args.receiver)
        summarize(*saved)
        with args.archive.open("xb") as stream:
            stream.write(gzip.compress(json.dumps(saved).encode(), mtime=0))
    else:
        summarize(*json.loads(gzip.decompress(args.archive.read_bytes())))
