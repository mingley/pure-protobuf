"""Aggregate complete captured cells, with pooled counts and medians across cell percentiles."""
import json
from pathlib import Path
from statistics import median
import sys

METRICS = (("first_response_latency_nanos", "first"), ("e2e_latency_nanos", "full"),
           ("service_latency_nanos", "service"), ("scheduling_lag_nanos", "lag"))
COUNT = ("offered_rpcs", "dispatched_rpcs", "completed_rpcs", "successful_rpcs", "failed_rpcs",
         "timeouts", "queue_overflows", "unstarted_rpcs", "unfinished_rpcs", "first_response_samples")


def main(out):
    screen = json.loads((out / "cells.json").read_text())
    groups = {}
    for cell in screen["cells"]:
        if cell.get("harness_error"):
            raise RuntimeError(f"{cell['dir']}: {cell['harness_error']}")
        m = cell["rpc"]
        values = dict((k, m[k]) for k in COUNT)
        values["status_errors"] = m["status_errors"]
        for field, label in METRICS:
            for percentile in ("p50", "p99"):
                key = percentile if label == "lag" else f"{percentile}_nanos"
                nanos = (m[field] or {}).get(key)
                values[label + "_" + percentile] = None if nanos is None else nanos / 1_000_000
        values["client_cpu_ms"] = cell["client_cpu_seconds"] * 1000
        values["server_cpu_ms"] = cell["server_cpu_ticks"] * 1000 / screen["host"]["server_ticks_per_second"]
        values["cgroup_throttled_ms"] = cell["cgroup_cpu_delta"]["throttled_usec"] / 1000
        groups.setdefault((cell["gap_ms"], cell["server"]), []).append(values)
    print("gap peer pairs", *COUNT, *(f"{label}_{p}_ms" for _, label in METRICS for p in ("p50", "p99")),
          "client_cpu_ms server_cpu_ms total_cgroup_throttled_ms status_errors")
    for (gap, peer), cells in sorted(groups.items()):
        latency_keys = [label + "_" + p for _, label in METRICS for p in ("p50", "p99")]
        medians = [(round(median(c[k] for c in cells), 3) if all(c[k] is not None for c in cells) else None)
                   for k in latency_keys + ["client_cpu_ms", "server_cpu_ms"]]
        errors = {}
        for cell in cells:
            for key, val in cell["status_errors"].items():
                errors[key] = errors.get(key, 0) + val
        print(gap, peer, len(cells), *(sum(c[k] for c in cells) for k in COUNT), *medians,
              round(sum(c["cgroup_throttled_ms"] for c in cells), 3), errors)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
