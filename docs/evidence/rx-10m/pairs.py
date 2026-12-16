"""Combine three RX-10j screens using the same binaries. Run separately from check.py."""
from collections import defaultdict
import gzip
import json
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, "docs/evidence/rx-10j")
import compare as bench

require = bench.require


def paired(rows, key):
    def number(m):
        return m[key] if key == "throughput_qps" else m[key]["p99_nanos"] / 1000
    a, r, b, t = [[number(x[arm]) for x in rows] for arm in bench.ARMS]
    def ratios(x, y):
        return [j/i if key == "throughput_qps" else i/j for i, j in zip(x, y, strict=True)]
    aa, ab = ratios(a, r), ratios(b, t)
    print(" ", key, *(round(median(x), 3) for x in [b, t, aa, ab]),
          sum(v > 1 for v in ab), "wins. A/A range", round(min(aa), 3), round(max(aa), 3),
          "A/B by run", [round(median(ab[i:i+4]), 3) for i in range(0, len(ab), 4)])


def report(folder):
    samples = defaultdict(list)
    hashes, cpus = None, None
    for n in range(1, 4):
        with gzip.open(folder / f"pairs-{n}.json.gz", "rt") as f:
            data = json.load(f)
        rows = defaultdict(dict)
        if n == 1:
            hashes, cpus = data["sha256"], data["cpus"]
        require(data["sha256"] == hashes and hashes["trial"] != hashes["base"]
                and data["cpus"] == cpus and data["workers"] == 2 and data["client"] == "base"
                and data["commands"] == bench.setup(False) and not data["primary"], "build or workload")
        for row, job in zip(data["rows"], bench.jobs(False), strict=True):
            bench.check(row, job)
            block, case, arm = job
            rows[case, block][arm] = row["metrics"]
        for case in bench.CASES:
            samples[case].extend(rows[case, i] for i in range(len(bench.orders)))
        print(n, len(data["rows"]) * bench.COUNT, "calls",
              data["end"]["nr_throttled"]-data["start"]["nr_throttled"], "throttles")
    print(hashes, cpus)
    print("case, metric, stock and trial medians, paired A/A and A/B medians, wins")
    for case in bench.CASES:
        print(case)
        if case != "unary":
            paired(samples[case], bench.FIRST)
        for key in (bench.TOTAL, "throughput_qps"):
            paired(samples[case], key)
    for arm in ("base", "trial"):
        f = json.loads((folder / f"{arm}-fair.json").read_text())
        bulk, small = (f["per_workload_class"][k] for k in ("bulk_streams", "competing_small_rpcs"))
        require(f["mode"] == "diagnostic_smoke" and f["peer_combination"] == "native/native"
                and not f["qualification"]["qualified"] and f["small_calls_while_bulk_in_flight"] > 0
                and f["per_endpoint"]["post_drain_probe_success"], "mixed progress")
        require(all(x["successful_calls"] > 0 and x["failed_calls"] == 0 for x in [bulk, small]), "failed call")
        print(arm, "bulk and small successes", bulk["successful_calls"], small["successful_calls"])


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
