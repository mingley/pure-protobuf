"""Replay RX-10m admission and child budget snapshots and the original wake checks."""
import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
from hashlib import sha256
import json
import lzma
import os
from pathlib import Path
from statistics import median
import struct
import sys
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10l")
import capture as probe
from report import analyze, require

ARMS = ("stock", "yield")
# The first 35 fields keep the RX-10l wire layout. The four appended
# fields encode admission, first poll and handler-poll budget (1 empty,
# 2 available) and policy (1 stock, 2 trial).
probe.STREAM = struct.Struct("<39Q")
CHARGES = {2: "read", 3: "write", 4: "batch", 5: "eof"}


def jobs(reverse=False):
    for block in range(4):
        for case in probe.CASES[::1 if block % 2 == 0 else -1]:
            # Opposite policy orders for the two depths, then reverse
            # both in the second capture.
            for mode in ARMS[::-1] if (case == "slots1") != reverse else ARMS:
                yield [block, case, mode]


def capture(path, stock, observer, reverse):
    def hashes():
        return [sha256(p.read_bytes()).hexdigest() for p in [stock, observer]]

    require(not path.exists() and not os.environ.get("LD_PRELOAD"), "output or observer")
    data = dict(hashes=hashes(), cpus=sorted(os.sched_getaffinity(0)), workers=2, reverse=reverse,
                commands=probe.COMMANDS, rows=[], start=probe.compare.cpu())
    for block, case, mode in jobs(reverse):
        with patch.dict(os.environ, RX_ADMISSION=mode):
            row = probe.run(stock, observer, [block, case, "ab-trial"])
        row["mode"] = mode
        data["rows"].append(row)
        print(block, case, mode, sum(r[15] > 0 for r in row["raw"]["streams"]), flush=True)
    data["end"] = probe.compare.cpu()
    require(hashes() == data["hashes"], "binary changed")
    with lzma.open(path, "xt", preset=6) as out:
        json.dump(data, out, separators=(",", ":"))


def validate(data):
    require(data["commands"] == probe.COMMANDS and data["workers"] == 2, "workload")
    require(len(data["hashes"]) == len(set(data["hashes"])) == 2, "client and observer hashes")
    counts = defaultdict(Counter)
    samples = defaultdict(list)
    for row, (block, case, mode) in zip(data["rows"], jobs(data.get("reverse", False)), strict=True):
        probe.compare.check(row, [block, case, "ab-trial"])
        require(row["mode"] == mode, "mode order")
        raw = row["raw"]
        c, _ = analyze(dict(raw, streams=[s[:35] for s in raw["streams"]]))
        out = counts[case, mode]
        out.update(c)
        starts = [p[14] for p in raw["polls"]]
        for s in raw["streams"]:
            admit, first, before, arm = s[35:]
            require(arm == ARMS.index(mode) + 1 and all(x in (1, 2) for x in [admit, first, before]),
                    "budget tags")
            push, poll, gate = (bisect_right(starts, s[i]) - 1 for i in (3, 4, 14))
            require(push <= poll <= gate and s[4] <= raw["polls"][poll][15], "owner order")
            require(push != poll or admit >= first, "budget increased")
            if admit == 1 and mode == "yield":
                require(push < poll and raw["polls"][push][1] == 0, "failed to yield")
            out["calls"] += 1
            out["admitted_empty"] += admit == 1
            out["polled_empty"] += first == 1
            out["new_poll"] += poll > push
            out["exhausted"] += bool(s[15])
            out["post_admit"] += bool(s[15]) and admit != 1
            out["post_first"] += bool(s[15]) and first != 1
            out["post_entry"] += bool(s[15]) and before != 1
            # A committed charge that drains this poll between the two
            # observations must precede the child's first poll.
            if s[15] and admit == 2 and first == 1 and push == poll == gate:
                charge = raw["polls"][poll][13]
                require(charge in CHARGES, "missing charge before first poll")
                out[CHARGES[charge] + "_miss"] += 1
            samples[case, mode].append((s[3] - s[0], s[5] - s[14], s[5] - s[0]))
    return counts, samples


def report(path):
    with lzma.open(path, "rt") as f:
        data = json.load(f)
    print(data["hashes"], data["cpus"], data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    counts, samples = validate(data)
    for key, count in counts.items():
        fields = ("calls", "admitted_empty", "new_poll", "polled_empty", "exhausted",
                  "post_admit", "post_first", "post_entry", "spare_before_dispatch")
        print(*key, {k: count[k] for k in fields})
        print("After admission, last charge", {k: count[k + "_miss"] for k in CHARGES.values()})
        for i, label in enumerate(["queue to admission", "handler check to headers", "queue to headers"]):
            times = sorted(values[i] for values in samples[key])
            print(label, "µs", round(median(times)/1000, 3), round(times[(99*len(times) - 1)//100]/1000, 3))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trace", type=Path)
    p.add_argument("--capture", type=Path, nargs=2)
    p.add_argument("--reverse", action="store_true", help="capture the opposite policy order")
    args = p.parse_args()
    if args.capture:
        capture(args.trace, *args.capture, args.reverse)
    report(args.trace)
