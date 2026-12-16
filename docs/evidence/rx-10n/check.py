"""Check which RPCs used the one-shot and when their first poll resumed."""
import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
import json
import lzma
from pathlib import Path
from re import fullmatch
from runpy import run_path
from statistics import median
from struct import Struct

# RX-10m already drives both policy orders, under the same load as RX-10l.
driver = run_path("docs/evidence/rx-10m/check.py")
probe = driver["probe"]
probe.STREAM = Struct("<41Q")
require = driver["require"]
ARMS = driver["ARMS"]


def slot(s, mode, polls, starts, occupied):
    """Validate one service poll, including cases that never took the slot."""
    def owner(t):
        i = bisect_right(starts, t) - 1
        require(i >= 0 and t <= polls[i][15], "outside poll")
        return i

    require(len(s) == 41 and all(type(x) is int and x >= 0 for x in s[35:]), "slot fields")
    admit, first, before, arm, park, resume = s[35:]
    require(arm == ARMS.index(mode) + 1 and all(x in (1, 2) for x in (admit, first, before)),
            "budget or policy")
    push, poll, gate = (owner(s[i]) for i in (3, 4, 14))
    require(push != poll or admit >= first, "budget increased")
    require(poll != gate or first >= before, "entry budget increased")
    changed = admit == 2 and first == 1
    if park or resume:
        require(changed and mode == "yield" and s[4] <= park < resume <= s[14],
                "unexpected deferral")
        require(poll == owner(park) < owner(resume) <= gate and polls[poll][1] == 0,
                "failed to defer")
        require(poll not in occupied, "two slots")
        occupied.add(poll)
    charge = None
    if changed and push == poll:
        charge = driver["CHARGES"].get(polls[poll][13])
        require(charge, "missing last charge")
    return poll, changed, charge


def validate(data):
    require(data["commands"] == probe.COMMANDS and data["workers"] == 2
            and len(set(data["hashes"])) == len(data["hashes"]) == 2
            and all(fullmatch("[0-9a-f]{64}", h) for h in data["hashes"]), "workload or hashes")
    counts, times = defaultdict(Counter), defaultdict(list)
    for row, (block, case, mode) in zip(data["rows"], driver["jobs"](data["reverse"]), strict=True):
        probe.compare.check(row, [block, case, "ab-trial"])
        require(row["mode"] == mode, "policy order")
        raw = row["raw"]
        base, _ = driver["analyze"](dict(raw, streams=[s[:35] for s in raw["streams"]]))
        c = counts[case, mode]
        c.update(base)
        polls = raw["polls"]
        starts = [p[14] for p in polls]
        occupied, candidates = set(), set()
        for s in raw["streams"]:
            poll, changed, charge = slot(s, mode, polls, starts, occupied)
            if changed:
                candidates.add(poll)
            if charge:
                c["last_before_" + charge] += 1
            c["calls"] += 1
            c["admitted_empty"] += s[35] == 1
            c["lost_budget"] += changed
            c["parked"] += bool(s[39])
            c["deferred_then_empty"] += bool(s[39] and s[15])
            c["miss_after_change"] += bool(changed and s[15])
            c["miss_empty_admit"] += bool(s[35] == 1 and s[15])
            c["exhausted"] += bool(s[15])
            times[case, mode].append((s[3]-s[0], s[4]-s[3], s[14]-s[4],
                                      s[5]-s[14], s[5]-s[0], s[6]-s[5]))
        require(occupied == (candidates if mode == "yield" else set()), "missing deferral")
    return counts, times


def report(path):
    with lzma.open(path, "rt") as f:
        data = json.load(f)
    print(data["hashes"], data["cpus"], data["end"]["nr_throttled"] - data["start"]["nr_throttled"],
          "throttles")
    counts, times = validate(data)
    for key, c in counts.items():
        labels = ("calls", "admitted_empty", "lost_budget", "parked", "deferred_then_empty",
                  "miss_after_change", "miss_empty_admit", "exhausted", "last_before_read", "last_before_write", "last_before_batch", "last_before_eof")
        print(*key, {k: c[k] for k in labels})
        for i, label in enumerate(("queue to admission", "admission to first poll",
                                   "first poll to gate", "gate to headers",
                                   "queue to headers", "headers to encode")):
            values = sorted(x[i] for x in times[key])
            print(label, "µs", round(median(values)/1000, 3), round(values[(99*len(values)-1)//100]/1000, 3))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", type=Path, nargs=2)
    parser.add_argument("--reverse", action="store_true")
    args = parser.parse_args()
    if args.capture:
        driver["capture"](args.path, *args.capture, args.reverse)
    report(args.path)
