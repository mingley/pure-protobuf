#!/usr/bin/env python3
"""Collect independent producer/receiver windows. No RPCs or external network."""
import argparse
import datetime
import hashlib
import json
from pathlib import Path
import platform
import random
import subprocess

N, WARM, STEP = 10_000, 64, 250_000
SEED = 924068
MODES = {"base": "timerfd", "repeat": "timerfd", "guard": "guard"}
CGROUP = Path("/sys/fs/cgroup")


def check(condition, reason):
    if not condition:
        raise ValueError(reason)


def schedule():
    rng = random.Random(SEED)
    labels = list(MODES)
    rng.shuffle(labels)
    # Assign each implementation each position once.
    for block, i in enumerate(rng.sample(range(3), 3)):
        for role in labels[i:] + labels[:i]:
            yield block, role


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def throttled():
    fields = dict(line.split() for line in (CGROUP / "cpu.stat").read_text().splitlines())
    return int(fields["nr_throttled"])


def parse(raw, guard=0):
    counts, *rows = raw.decode().splitlines()
    cpu, sender, receiver = map(int, counts.split())
    check(0 < max(sender, receiver) <= cpu and min(sender, receiver) > 0, "thread CPU")
    check(len(rows) == N + WARM, "incomplete window")
    early, wake, admission = zip(*(map(int, r.split()) for r in rows), strict=True)
    for a, b in zip(wake, admission):
        check(0 <= a <= b, "admission before producer submit")
    for a, b in zip(early, wake):
        check(0 <= a <= b + guard, "timer read before expiry or after submit")
    for series in (early, wake, admission):
        check(all(x <= y + STEP for x, y in zip(series, series[1:])), "timestamp reversed")
    return cpu, sender, receiver, wake[WARM:], admission[WARM:], early[WARM:]


def cpus(spec):
    cpulist = set()
    for part in spec.split(","):
        bounds = [int(v) for v in part.split("-")]
        check(1 <= len(bounds) <= 2 and 0 <= bounds[0] <= bounds[-1] < 65536, "CPU list")
        cpulist.update(range(bounds[0], bounds[-1] + 1))
    return cpulist


def topology(meta):
    cores = [meta["sender"], meta["receiver"]]
    check(all(type(v) is int and 0 <= v < 1024 for v in cores), "CPU")
    check(len(set(cores)) == 2 and set(cores) <= cpus(meta["cpuset"]), "affinity")
    siblings = list(map(cpus, meta["siblings"]))
    check(all(cpu in group for cpu, group in zip(cores, siblings, strict=True))
          and siblings[0].isdisjoint(siblings[1]), "shared CPU core")


def capture(args):
    root = args.out
    exe = args.binary.resolve()
    check(0 <= args.sender < 1024 and 0 <= args.receiver < 1024 and
          args.sender != args.receiver, "two different cores required")
    root.mkdir()
    meta = dict(source=sha(Path(__file__).with_name("admit.rs")), binary=sha(exe),
                system=platform.platform(), utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                cpuset=(CGROUP / "cpuset.cpus.effective").read_text().strip(),
                isolated=Path("/sys/devices/system/cpu/isolated").read_text().strip(),
                nohz_full=Path("/sys/devices/system/cpu/nohz_full").read_text().strip(),
                siblings=[Path(f"/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list")
                          .read_text().strip() for cpu in [args.sender, args.receiver]],
                guard_ns=80_000, modes=MODES,
                cpu_model=next(l.split(":", 1)[1].strip() for l in
                               Path("/proc/cpuinfo").read_text().splitlines() if l.startswith("model name")),
                nofile=next(s.strip() for s in Path("/proc/self/limits").read_text().splitlines()
                            if s.startswith("Max open files")),
                rt_priority=next(s.strip() for s in Path("/proc/self/limits").read_text().splitlines()
                                 if s.startswith("Max realtime priority")),
                cpu_max=(CGROUP / "cpu.max").read_text().strip(),
                slack_ns=int(Path("/proc/self/timerslack_ns").read_text()),
                sender=args.sender, receiver=args.receiver, seed=SEED,
                measured=N, warm=WARM, step_ns=STEP)
    topology(meta)
    (root / "manifest.json").write_text(json.dumps(meta, indent=2) + "\n")
    with (root / "windows.jsonl").open("x") as log:
        for block, role in schedule():
            cmd = [exe, MODES[role], str(args.sender), str(args.receiver)]
            before = throttled()
            raw = subprocess.check_output(cmd, timeout=10)
            count = throttled() - before
            file = root / f"{block}-{role}.txt"
            file.write_bytes(raw)
            cpu, _, _, wake, admit, _ = parse(raw, 80_000 if role == 'guard' else 0)
            row = dict(block=block, role=role, sha256=sha(file), throttled=count)
            print(json.dumps(row), file=log, flush=True)
            print(block, role, "p99 ns", sorted(wake)[9899], sorted(admit)[9899],
                  "process ns/tick", cpu // (N + WARM), "throttled", count, flush=True)
    check(sha(exe) == meta["binary"], "binary changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("capture",))
    parser.add_argument("binary", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--sender", type=int, required=True)
    parser.add_argument("--receiver", type=int, required=True)
    capture(parser.parse_args())
