"""CL-09p absolute start offsets. Local generator only, no RPCs."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import platform
import random
import re
import subprocess
import sys
import time

DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(DIR.parent))
from compare import (CGROUP, GUARD, HERE, N, SEED, STEP, WARM, WORKLOAD,
                     check, parse, prior, sha, stats, throttled, topology)
from submit import split

MS = 1_000_000
SOURCES = {"base.rs": "dabcf4d1628580e530cda8ece63ee7157f00802cb26378db9ac26c8eda0433cd",
           "queue.rs": "63c47c6433a8ce7aa25496d0eb76f99ca69ceb50514ab922034c46db51de5afc"}


def order():
    rng = random.Random(SEED)
    for offset in rng.sample([0, 125_000, 250_000, 375_000], 4):
        for role in rng.sample(["base", "repeat", "queue"], 3):
            yield offset, role


def collect(work, sender, receiver):
    for offset, role in order():
        exe = work / ("queue" if role == "queue" else "base")
        before = throttled()
        raw = subprocess.check_output([exe, "guard", str(sender), str(receiver), str(offset)], timeout=10)
        yield dict(phase=offset, role=role, before=before, after=throttled(),
                   sha256=hashlib.sha256(raw).hexdigest(), data=raw.decode())


def capture(work, sender, receiver):
    files = {s: sha(work / s) for s in ["base", "queue", *SOURCES]}
    check(all(files[k] == v for k, v in SOURCES.items()), "generated sources")
    root = Path("/sys/devices/system/cpu")
    meta = dict(workload=WORKLOAD, sender=sender, receiver=receiver,
                system=platform.platform(), utc=time.time(), files=files,
                cpu_max=(CGROUP / "cpu.max").read_text().strip(),
                cpuset=(CGROUP / "cpuset.cpus.effective").read_text().strip(),
                isolated=(root / "isolated").read_text().strip(),
                siblings=[(root / f"cpu{i}/topology/thread_siblings_list").read_text().strip()
                          for i in (sender, receiver)])
    topology(meta)
    log = work / "windows.jsonl"
    with log.open("x") as f:
        print(json.dumps(meta), file=f, flush=True)
        for row in collect(work, sender, receiver):
            print(json.dumps(row), file=f, flush=True)
    check(all(sha(work / k) == v for k, v in files.items()), "files changed during capture")
    return log.read_bytes()


def window(row, budget):
    header, data = row["data"].split("\n", 1)
    start, first_read, first_submit = map(int, header.split())
    check(start > GUARD and start % MS == row["phase"], "wrong due phase")
    cpu, submit, admit, warm_rejected = parse(data, row["role"])
    t, s, _ = map(int, data.splitlines()[1].split())
    check((first_read, first_submit) == (start - GUARD + t, start + s), "absolute timestamps")
    read99, counts, halves = split(data, budget)
    latency, late = stats(submit, admit, budget)
    check(sum(counts) == late[1], "submission totals")
    phases = [(start + (WARM + i) * STEP) % MS for i in range(4)]
    by_phase = [dict(zip(phases, h, strict=True)) for h in halves]
    last = max((i * STEP + a for i, a in enumerate(admit) if a >= 0), default=0)
    end = start + WARM * STEP + max(last, (N - 1) * STEP + submit[-1])
    return dict(start=start, end=end, first_read=first_read, first_submit=first_submit,
                cpu=cpu, warm_rejected=warm_rejected, late=late, counts=counts,
                p99=(read99, latency[1], latency[4]), halves=by_phase)


def replay(raw):
    meta, *rows = [json.loads(line) for line in raw.splitlines()]
    topology(meta)
    files = meta["files"]
    check(meta["workload"] == WORKLOAD and all(files[k] == v for k, v in SOURCES.items()),
          "workload or source")
    check(files["base"] != files["queue"] and all(re.fullmatch("[a-f0-9]{64}", files[k])
          for k in ("base", "queue")), "binary hashes")
    check(len({row["sha256"] for row in rows}) == len(rows), "duplicate window")
    budget = max(prior(HERE.parent / "cl-09m/rows.jsonl"))
    windows = {}
    previous = end = 0
    for key, row in zip(order(), rows, strict=True):
        check((row["phase"], row["role"]) == key, "schedule")
        check(type(row["before"]) is type(row["after"]) is int and
              previous <= row["before"] <= row["after"], "throttling")
        previous = row["after"]
        check(hashlib.sha256(row["data"].encode()).hexdigest() == row["sha256"], "samples")
        w = window(row, budget)
        check(w["start"] > end, "overlapping windows")
        end = w["end"]
        windows[key] = w
    return meta, windows, sum(r["after"] - r["before"] for r in rows), budget


def report(meta, windows, throttles, budget):
    print(f"Diagnostic only. CPUs {meta['sender']}/{meta['receiver']}, isolated list "
          f"{meta['isolated']!r}, {throttles} throttle events, budget {budget/10000:.4f} µs.")
    print("First due, timer expiry, read and submit phase, arm, p99 (read/submit/admit),"
          " CPU per offer (process/sender/receiver) in µs. Warmup rejects, rejects, late"
          " (submit/handoff/admit), ≥tick (submit/admit), due µs:misses in each half"
          " when read and previous submit were by due.")
    for (_, role), w in windows.items():
        start = w["start"]
        times = [start, start - GUARD, w["first_read"], w["first_submit"]]
        print(*(f"{v%MS/1000:.3f}" for v in times), role,
              *("—" if v is None else f"{v/1000:.2f}" for v in w["p99"]),
              *(f"{v/(N+WARM)/1000:.2f}" for v in w["cpu"]), w["warm_rejected"], *w["late"],
              *({k//1000: v for k, v in sorted(half.items())} for half in w["halves"]))
    print("Measured attempts", len(windows) * N, "warmups", len(windows) * WARM,
          "warmup rejections", sum(w["warm_rejected"] for w in windows.values()))
    print("Read/submit/admission p99 within historical budget",
          [sum(x is not None and 10 * x <= budget for x in col)
           for col in zip(*(w["p99"] for w in windows.values()), strict=True)])
    print("Submission misses by previous, read, partial budget left, both by due")
    for key in ("late", "counts"):
        print(key, *map(sum, zip(*(w[key] for w in windows.values()), strict=True)))
    for offset in sorted({p for p, _ in windows}):
        halves = [h for (p, _), w in windows.items() if p == offset for h in w["halves"]]
        sums = {p: sum(h[p] for h in halves) for p in halves[0]}
        peak = max(sums, key=sums.get)
        consistent = sum(all(h[peak] > h[k] for k in h if k != peak) for h in halves)
        print("Start µs", offset//1000, "misses by due phase", {p//1000: v for p, v in sums.items()},
              "total", sum(sums.values()), "halves with same unique peak", consistent)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=Path, default=DIR / "raw.jsonl.gz")
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--sender", type=int, default=0)
    parser.add_argument("--receiver", type=int, default=4)
    args = parser.parse_args()
    if args.capture:
        check(not args.archive.exists(), "archive exists")
        raw = capture(args.capture.resolve(), args.sender, args.receiver)
        report(*replay(raw))
        with args.archive.open("xb") as out:
            out.write(gzip.compress(raw, mtime=0))
    else:
        report(*replay(gzip.decompress(args.archive.read_bytes())))
