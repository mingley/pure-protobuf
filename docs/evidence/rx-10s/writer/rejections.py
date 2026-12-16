"""Validate the two failed RX-10r attempts and compare scheduling lag only."""
import gzip
import json
import sys
from pathlib import Path

sys.path.insert(0, "docs/evidence/rx-10r")
import check as prior
from check import require


def inspect():
    complete, stopped = [], []
    for name, size, rejected in (("fixed.gz", 1, 1), ("repeat-fixed.gz", 26, 8)):
        prior.failed(name, size, rejected)  # Must stop on that exact client failure.
        with gzip.open(prior.HERE/name, "rt") as f:
            next(f)
            for line in f:
                row = json.loads(line)
                if row["job"][2] != 0:
                    continue  # Only constant 2,000/s bursts.
                m = row["metrics"]
                require("--rate=2000" in row["commands"][1]
                        and "--max-in-flight=8" in row["commands"][1]
                        and "offer_trace" not in m, "workload")
                lag = m["scheduling_lag_nanos"]
                require(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= m["duration_nanos"],
                        "scheduling lag")
                if m["queue_overflows"]:
                    stopped.append((lag["max"], m["queue_overflows"]))
                else:
                    complete.append(lag["max"])
    require(stopped == [(4161868, 1), (6387886, 8)] and len(complete) == 13
            and max(complete) == 3118847, "lag or population")
    print("Max lag (ns), rejects", stopped, "complete burst launches", len(complete),
          "highest maximum", max(complete))


if __name__ == "__main__":
    inspect()
