"""Check the cooperative budget on a single connection. Timings are diagnostic only."""
import argparse
from collections import Counter
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
from struct import Struct

from compare import COUNT, check, cpu, run, require, commands
from prepare import PIN

WAKES = Struct("<3Q")
POLL = Struct("<14Q")
NAMES = ("entry", "exit", "read", "write", "data", "eof", "read_wait", "write_wait",
         "messages", "immediate", "fallback_messages", "handlers", "no_budget", "last")
CASES = ("slots8", "slots1")


def jobs():
    for block in range(4):
        for case in CASES[::1 if block % 2 == 0 else -1]:
            yield [block, case, "ab-trial"]


def decode(raw):
    wakes = WAKES.unpack_from(raw)
    rows = list(POLL.iter_unpack(raw[WAKES.size:]))
    return dict(wakes=wakes, polls=rows)


def totals(trace):
    rows, wakes = trace["polls"], trace["wakes"]
    require(rows and len(wakes) == 3 and all(type(v) is int and v >= 0 for v in wakes), "wakes")
    out = Counter(dict(zip(("local", "remote", "idle"), wakes)))
    for values in rows:
        require(all(type(v) is int and v >= 0 for v in values), "invalid counter")
        r = dict(zip(NAMES, values, strict=True))
        used = r["entry"] - r["exit"]
        direct = sum(r[k] for k in NAMES[2:6])
        require(0 <= r["exit"] <= r["entry"] <= 128 and direct <= used, "poll budget")
        require(r["no_budget"] <= r["handlers"] and r["immediate"] <= r["data"] <= r["messages"],
                "invalid progress")
        require(r["last"] in (0, 2, 3, 4, 5), "unknown final charge")
        if r["exit"] > 0:
            require(not r["last"] and not r["no_budget"], "inconsistent exhaustion")
        else:
            require(r["last"] or not used or direct < used, "missing final charge")
            name = NAMES[r["last"]] if r["last"] else ("inherited" if not used else "other")
            require(not r["last"] or r[name] > 0, "no charge of this kind")
            out[f"last_{name}"] += 1
            out[f"delayed_{name}"] += r["no_budget"]
        out["polls"] += 1
        out["partial"] += int(r["entry"] < 128)
        out["used"] += used
        out["other"] += used - direct
        out.update({k: r[k] for k in NAMES[2:-1]})
    require(out["handlers"] == COUNT and out["messages"] + out["fallback_messages"] == COUNT * 4,
            "missing responses")
    return out


def capture(out, base, server):
    require(not os.environ.get("LD_PRELOAD") and not out.exists(), "environment or output")
    def hashes():
        return [sha256(p.read_bytes()).hexdigest() for p in (base, server)]
    data = dict(sha256=hashes(), source=PIN, commands={k: commands(k) for k in CASES},
                cpus=sorted(os.sched_getaffinity(0)), start=cpu(), rows=[])
    for job in jobs():
        trace = {}
        row = run(base, server, job, lambda raw: trace.update(decode(raw)))
        check(row, job)
        print(*job[:2], totals(trace), flush=True)
        data["rows"].append(dict(row, trace=trace))
    data["end"] = cpu()
    require(hashes() == data["sha256"], "binary changed")
    with out.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def report(out):
    data = json.loads(gzip.decompress(out.read_bytes()))
    require(data["source"] == PIN and len(set(data["sha256"])) == 2 and
            data["commands"] == {k: commands(k) for k in CASES}, "source, binaries or workload")
    sums = {case: Counter() for case in CASES}
    for row, job in zip(data["rows"], jobs(), strict=True):
        check(row, job)
        sums[job[1]].update(totals(row["trace"]))
    print("CPUs", data["cpus"], "throttles", data["end"]["nr_throttled"] - data["start"]["nr_throttled"])
    for case, counters in sums.items():
        print(case, json.dumps(dict(sorted(counters.items()))))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--capture", nargs=2, type=Path, metavar=("BASE", "PROBE"))
    args = parser.parse_args()
    if args.capture:
        capture(args.out, *(p.resolve() for p in args.capture))
    report(args.out)
