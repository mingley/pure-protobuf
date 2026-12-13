"""Check generator control and endpoint populations separately, then show lag."""

import argparse
import gzip
import json
import math
from pathlib import Path

from measure import HERE, cases, digest, jobs

BINARY = "5b125bab6161c539651e437d971efbf6d6302a8c20a6363e15d9df2f9fbd2e10"
TEMPLATE = "c071252128adbb6929ce8eed15c28fa68f04b4844d331adc8aaa127920cacda4"


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def replay(data, binary=BINARY):
    check(data["binary"] == binary and data["driver"] == digest(HERE / "measure.py") and
          data["template"] == TEMPLATE == digest(Path(cases.__file__)) and
          data["original"] == cases.DRIVER == digest(HERE.parent / "grpc-offer-trace-20261211" /
                                                       "capture.py"), "different build or driver")
    lines = []
    for row, job in zip(data["cells"], jobs(), strict=True):
        check(row["job"] == job, "different workload or order")
        m = row["metrics"]
        lag = m["scheduling_lag_nanos"]
        elapsed = m["elapsed_nanos"] if "control" in job else m["duration_nanos"]
        check(elapsed >= 4095 * 125_000, "stopped before the last scheduled task")
        check(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= elapsed, "lag percentiles")
        check(m.get("first_unoffered_ns") is None and "offer_trace" not in m, "incomplete or traced")
        if "control" in job:
            check(m["kind"] == "generator_control" and m["distribution"] == "constant" and
                  (m["requested_tasks"], m["rate"], m["max_in_flight"], m["window_secs"]) ==
                  (4096, 8000, 32, 15) and m["seed"] is None, "different generator settings")
            check(not any(k.endswith("_rpcs") for k in m) and "throughput_qps" not in m and
                  "e2e_latency_nanos" not in m, "endpoint fields in control")
            ok, rejected = m["completed_tasks"], m["rejected_tasks"]
            check(m["offered_tasks"] == ok + rejected == 4096 and m["dispatched_tasks"] == ok
                  and m["failed_tasks"] == m["unfinished_tasks"] == 0, "task counts")
            label, mask = "control", job["cpus"]
            check(row["process_cpu_seconds"] > 0, "control CPU")
            extra = (round(row["process_cpu_seconds"] * 1000, 2), "-", "-", "-", "-")
        else:
            ready = row["ready"]
            check(ready["transport"] == job["peer"] and ready["compression"] == "identity" and
                  ready["response_channel_depth"] == "8" and not int(ready.get("reply_gap_ms", 0)),
                  "wrong server")
            for key, value in dict(payload_pattern="noise", payload_validation="full-body",
                                   payload_seed=7, payload_request_bytes=1024,
                                   payload_response_bytes=1024).items():
                check(m[key] == value and ready[key] == str(value), "different payload")
            ok, rejected = m["successful_rpcs"], m["queue_overflows"]
            check(m["warmup_successful_rpcs"] == 32 and m["offered_rpcs"] == ok + rejected == 4096
                  and m["completed_rpcs"] == m["dispatched_rpcs"] == m["attempted_rpcs"] ==
                  m["first_response_samples"] == ok > 0 and m["unstarted_rpcs"] == rejected
                  and m["failed_rpcs"] == m["unfinished_rpcs"] == m["timeouts"] == 0
                  and m["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {}),
                  "RPC counts")
            for name in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
                dist = m[name]
                check(dist["histogram"]["total_count"] == ok and
                      0 < dist["p50_nanos"] <= dist["p99_nanos"] <= dist["max_nanos"] <= m["duration_nanos"],
                      "latency distribution")
            end = m["e2e_latency_nanos"]
            p50, p99 = end["p50_nanos"], end["p99_nanos"]
            label, mask = job["role"] + "->" + job["peer"], "1"
            qps = ok * 1e9 / m["duration_nanos"]
            check(math.isclose(qps, m["throughput_qps"], rel_tol=1e-12), "throughput")
            extra = ("-", round(qps, 1), p50, p99, f'{100 * lag["p50"] / p50:.1f}')
        check(row["exit"] == int(rejected > 0), "exit status")
        lines.append((job["block"], label, mask, ok, rejected, lag["p50"], lag["p99"], *extra))
    return lines


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--input", type=Path, default=HERE / "cells.json.gz")
    p.add_argument("--binary", type=Path, help="pin a local capture to this executable")
    args = p.parse_args()
    batch = json.loads(gzip.decompress(args.input.read_bytes()))
    print("block case client_cpus completed rejected lag_p50_ns lag_p99_ns control_cpu_ms "
          "rpc_success_per_sec end_p50_ns end_p99_ns lag_p50_pct")
    for line in replay(batch, digest(args.binary) if args.binary else BINARY):
        print(*line)
