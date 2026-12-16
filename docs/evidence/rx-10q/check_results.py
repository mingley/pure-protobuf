"""Cross-check RX-10q's published launch controls and selected reply timings."""
from pathlib import Path
from statistics import median

from channel import intervals, load, old, outside, pair, require, validate

HERE = Path(__file__).resolve().parent


def controls(groups, depth):
    pairs, qps, effects = [], [], []
    for mode in ("stock", "repeat"):
        ab = old.server_pairs(groups[depth, "native", mode], groups[depth, "tonic", mode])
        qps.append(round(median(p[2] for p in ab), 3))
        pairs.extend(ab)
    for peer in ("native", "tonic"):
        base = groups[depth, peer, "stock"]
        for mode in ("repeat", "trace"):
            launches = zip(base, groups[depth, peer, mode], strict=True)
            effects.append(round(median(b["latency"][1]/a["latency"][1] for a, b in launches), 3))
    return (qps, sum(a < 1 for a, _, _ in pairs), sum(b < 1 for _, b, _ in pairs),
            sum(c >= 1.5 for _, _, c in pairs), effects)


def stages(group, native):
    measured = list(map(intervals, group))
    labels = ("gap", "prepare", "channel", "to_submit", "to_write", "after_return", "write_bound")
    for t in measured:
        require(t["gap"] == sum(t[k] for k in labels[1:5])
                and 0 <= t["after_return"] <= t["channel"], "non-overlapping accounting")
    return (len(group), [median(t[k] for t in measured) for k in labels],
            median(c["data_submit"]-c["receive"] for c in group),
            sum(c["data_submit"] <= max(c["producer"], c["header_start"]) for c in group),
            sum(2*t["to_submit"] > t["gap"] for t in measured),
            sum(c["receive"] < c["send_complete"] for c in group),
            sum(c["first_data"] >= 2*pair.MESSAGE for c in group),
            [sum(bool(c["spans"]) for c in group), median(map(outside, group)),
             median(intervals(c)["to_submit"]-outside(c) for c in group)] if native else None)


def inspect(path):
    rows = load(path)
    groups, _ = old.validate(rows)
    tails = validate(rows)
    cfg = rows[0]
    require(cfg["count"] == 2048 and cfg["blocks"] == 6 and not cfg["trace_only"]
            and cfg["cpus"] == [0, 1, 2, 3] and rows[-1]["throttles"] == 0, "conditions")
    require(sum(r["ok"] for r in rows[1:-1]) == 147456
            and sum(r["joined"] for r in rows[1:-1]) == 49152, "sample size")
    previous = load(Path("docs/evidence/rx-10o/compact.jsonl.gz"))[0]["hashes"]
    require(all(cfg["hashes"][name] == previous[name] for name in ("stock", "socket.so"))
            and cfg["hashes"]["obs"] != previous["obs"], "binary controls")
    results = []
    for depth in (1, 8):
        results.append(controls(groups, depth))
        print(depth, "untraced controls and first p99 sensitivity", results[-1])
        for peer in ("native", "tonic"):
            calls = tails[depth, peer, False, False]
            results.append(stages(calls, peer == "native"))
            print(depth, peer, "later calls, stages (ns), submit timing, overlap, batch, polls", results[-1])
    return results


if __name__ == "__main__":
    a, b = (HERE / f"{name}.gz" for name in ("results", "repeat"))
    first, second = load(a), load(b)
    require(first[0] == second[0] and first != second, "repeat")
    # Per depth, the three rows hold untraced controls, pbrs and Tonic.
    require(inspect(a) == [
        ([1.069, 0.954], 7, 6, 0, [1.441, 1.178, 0.963, 0.983]),
        (96, [169018, 200, 5921.5, 139286.5, 12978.5, 5711, 192960.5],
         139286.5, 0, 82, 0, 95, [96, 8183, 133593.5]),
        (100, [11778, 0, 0, 0, 11778, 0, 16239], 350.5, 64, 1, 0, 0, None),
        ([0.844, 0.962], 12, 12, 0, [0.799, 1.115, 0.954, 1.022]),
        (65, [26534, 251, 6214, 991, 12308, 5933, 32878], 991, 0, 4, 0, 65, [4, 0, 991]),
        (99, [16084, 0, 0, 0, 16084, 0, 22864], 811, 79, 1, 0, 99, None),
    ], "first capture")
    require(inspect(b) == [
        ([0.959, 1.048], 5, 5, 0, [0.988, 1.070, 0.903, 0.907]),
        (93, [147869, 181, 7786, 97655, 11637, 7296, 161765],
         97655, 0, 77, 0, 93, [93, 6259, 91876]),
        (84, [13354.5, 0, 0, 0, 12277.5, 0, 15963.5], 396, 60, 1, 0, 0, None),
        ([0.751, 0.845], 12, 11, 0, [1.002, 0.817, 0.872, 0.939]),
        (35, [17701, 260, 6275, 921, 10245, 4672, 25403], 922, 1, 1, 0, 35, [1, 0, 921]),
        (83, [7180, 0, 0, 0, 5498, 0, 11477], 751, 53, 1, 0, 83, None),
    ], "repeat capture")
