"""Check published RX-10p numbers offline. Use overlap.py for fresh runs."""
import gzip
import json
from pathlib import Path
from statistics import median

from overlap import old, require, union, validate

HERE = Path(__file__).resolve().parent


def load(path):
    with gzip.open(path, "rt") as f:
        return [json.loads(line) for line in f]


def inspect(rows):
    groups, _ = old.validate(rows)
    tails, background = validate(rows)
    require(rows[0]["count"] == 2048 and rows[0]["blocks"] == 6 and not rows[0]["trace_only"]
            and rows[0]["cpus"] == [0, 1, 2, 3] and rows[-1]["throttles"] == 0, "conditions")
    require(sum(r["ok"] for r in rows[1:-1]) == 147456
            and sum(r["joined"] for r in rows[1:-1]) == 49152, "sample size")

    ratios, comparisons, sensitivity = [], [], []
    for mode in ("stock", "repeat"):
        ab = old.server_pairs(groups[8, "native", mode], groups[8, "tonic", mode])
        ratios.append(round(median(t[2] for t in ab), 3))
        comparisons.extend(ab)
    for peer in ("native", "tonic"):
        base = groups[8, peer, "stock"]
        for mode in ("repeat", "trace"):
            pairs = zip(base, groups[8, peer, mode], strict=True)
            sensitivity.append(round(median(b["latency"][1]/a["latency"][1] for a, b in pairs), 3))
    require(all(qps < 1.5 for _, _, qps in comparisons), "eight-slot throughput target")
    print("8 slots, paired RPC/s, Tonic lower first p99, p99 repeat/stock and trace/stock",
          ratios, sum(t[0] < 1 for t in comparisons), sensitivity)

    later = tails[8, "native", False, False]
    first = tails[8, "native", False, True]
    require(all(not c["older"] for c in first), "older overlap at startup")
    non_tail, overlapping, _ = map(sum, zip(*background[8]))
    counts = [len(first), len(later), sum(union(c["older"], 0, c["decoded"]) > 0 for c in later),
              overlapping, non_tail]
    print("8 slots, nondeferred tail first 8, later, later overlap, outside overlap, outside total", counts)
    dispatch = []
    if rows[0]["client_probe"]:
        dispatch = [median(c["headers_first"] for c in later),
                    median(c["request_end"] for c in later),
                    median(max(0, c["queued"] - c["headers_last_end"]) for c in later),
                    median(c["queued"] - c["headers_last_start"] for c in later),
                    median(c["admitted"] - c["queued"] for c in later)]
        print("8 slots, dispatch, request return, queue bounds, admission delay (ns)", dispatch)
    producer = []
    for peer in ("native", "tonic"):
        calls = tails[1, peer, False, False]
        producer.extend((len(calls), median(c["data_start"] - max(c["producer"], c["header_start"])
                                          for c in calls)))
    print("1 slot, later count and median ns after producer and header write start, pbrs then Tonic", producer)
    return ratios, sum(t[0] < 1 for t in comparisons), sensitivity, counts, dispatch, producer


def main():
    baseline, current = (load(HERE / f"{name}.gz") for name in ("baseline", "results"))
    original = load(Path("docs/evidence/rx-10o/compact.jsonl.gz"))
    for before, after in zip(original, baseline, strict=True):
        require(all(after[k] == v for k, v in before.items()), "RX-10o export mismatch")
    require(baseline[0]["hashes"] == current[0]["hashes"] and
            baseline[0]["client_probe"] is None and current[0]["client_probe"], "probe or binaries")
    print("Reprocessed RX-10o")
    require(inspect(baseline) == ([0.838, 0.814], 11, [1.051, 0.961, 0.848, 1.226],
                                  [10, 84, 4, 1093, 11668], [], [109, 123518, 105, 14371]),
            "retained baseline")
    print("With client write timestamps")
    require(inspect(current) == ([1.138, 1.053], 9, [0.944, 1.057, 1.073, 1.489],
                                 [12, 50, 6, 1333, 11661],
                                 [10428, 16564.5, 27946.5, 32355, 65883],
                                 [84, 99895.5, 95, 12879]), "retained request trace")


if __name__ == "__main__":
    main()
