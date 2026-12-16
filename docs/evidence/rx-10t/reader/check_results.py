"""Check that both samples use the RX-10q binaries and verify retained totals."""
from pathlib import Path
from statistics import median
from unittest.mock import patch

from reader import channel, intervals, old, require, schedule, validate

HERE = Path(__file__).resolve().parent


def summary(rows):
    groups = validate(rows)
    cfg = rows[0]
    require(cfg["hashes"] == channel.load("docs/evidence/rx-10q/results.gz")[0]["hashes"]
            and cfg["blocks"] == 6 and cfg["cpus"] == [0, 1, 2, 3] and cfg["count"] == 2048
            and not cfg["trace_only"], "pinned launch controls")
    require(sum(r["ok"] for r in rows[1:-1]) == 73728 and sum(r["joined"] for r in rows[1:-1]) == 24576,
            "calls or joins")
    with patch.object(old, "schedule", schedule):
        arms, _ = old.validate(rows)
    controls = [old.server_pairs(arms[8, "native", m], arms[8, "tonic", m]) for m in ("stock", "repeat")]
    pairs = controls[0] + controls[1]
    result = [[rows[-1]["throttles"], *(round(median(q for _, _, q in p), 3) for p in controls),
               sum(a < 1 for a, _, _ in pairs), sum(b < 1 for _, b, _ in pairs),
               sum(q >= 1.5 for _, _, q in pairs)]]
    for peer, deferred in (("native", False), ("tonic", False), ("native", True)):
        calls = groups[peer, deferred, False]
        cases = [intervals(c) for c in calls]
        parts = ["until_read", "in_read", "after_read"]
        require(all(r["after_write"] == sum(r[k] for k in parts) for r in cases), "time partition")
        post = [r for r in cases if 2*r["after_write"] > r["first"]]
        result.append([len(cases), *(median(r[k] for r in cases) for k in ["first", *parts]),
                       sum(2*r["read_to_decode"] > r["first"] for r in cases), len(post),
                       *(sum(2*r[k] > r["after_write"] for r in post) for k in parts)])
        if peer == "native" and not deferred:
            late = [c for c in calls if 2*(c["decoded"]-c["frame_read"]) > c["decoded"]]
            before = [c for c,r in zip(calls, cases, strict=True)
                      if 2*r["after_write"] > r["first"] and 2*r["until_read"] > r["after_write"]]
            peers = [len(c["peers"]) for c in late]
            fresh = [sum(start > c["frame_read"] for _, start, _ in c["peers"]) for c in late]
            result.append([len({c["block"] for c in before}), len({c["block"] for c in late}),
                           min(peers), median(peers), max(peers), sum(map(bool, fresh)), median(fresh),
                           sum(c["frame_read"] != c["payload_end"] for c in calls)])
        if deferred:
            result.append(sum(2*(c["submitted"]-c["first"]) > c["decoded"] for c in calls))
    return result


if __name__ == "__main__":
    first, repeat = (channel.load(HERE/name) for name in ("results.gz", "repeat.gz"))
    require(first[0] == repeat[0] and first != repeat, "same configuration, distinct captures")
    # Per run, verify the untraced controls, later pbrs calls, progress of
    # other streams, Tonic calls, deferred pbrs calls and service delays.
    require(summary(first) == [
        [0, 0.762, 1.126, 11, 11, 0],
        [34, 952020, 17453, 3931, 24964.5, 9, 16, 7, 0, 9],
        [1, 3, 25, 41, 64, 9, 34, 3],
        [88, 539389.5, 40229, 5202.5, 40074.5, 6, 27, 15, 0, 6],
        [73, 1147340, 5257, 1767, 10380, 1, 1, 0, 0, 1], 72,
    ], "first capture")
    require(summary(repeat) == [
        [0, 0.928, 0.806, 10, 9, 1],
        [62, 2558666, 28337, 5548, 37746.5, 9, 21, 11, 1, 9],
        [2, 6, 2, 41, 403, 8, 34, 6],
        [79, 482055, 46454, 5488, 61481, 7, 24, 11, 0, 12],
        [48, 1181340, 10025.5, 2048, 8037, 3, 3, 0, 0, 3], 41,
    ], "repeat capture")
    print("Verified controls and first-reply timings in both captures.")
