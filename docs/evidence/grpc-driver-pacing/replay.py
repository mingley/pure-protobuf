"""Verify both arms, preserve failed offers and report per-run pacing and CPU."""

import argparse
import gzip
import json
import math
from pathlib import Path

from sweep import HERE, binaries, jobs, sources

BUILDS = {"base": "b7e641dd4b335f057600ee78fdcee39b2ce55a58e57e63410b3d1264a8992500",
          "candidate": "446e00228a961ea697d4c4de55a7a569a3bcd85e142eeaf37e8fad0b8e04d5b9"}


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def rpc(row, job):
    ready, m = row["ready"], row["metrics"]
    check(ready["transport"] == job["peer"] and ready["compression"] == "identity"
          and ready["response_channel_depth"] == "8"
          and int(ready.get("reply_gap_ms", 0)) == job["gap_ms"], "peer configuration")
    for k, value in dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
                         payload_request_bytes=1024, payload_response_bytes=1024).items():
        check(m[k] == value and ready[k] == str(value), "payload mismatch")
    ok, rejected = m["successful_rpcs"], m["queue_overflows"]
    check(m["warmup_successful_rpcs"] == 32 and m["offered_rpcs"] == ok + rejected == job["count"]
          and m["completed_rpcs"] == m["dispatched_rpcs"] == m["attempted_rpcs"] ==
          m["first_response_samples"] == ok > 0 and m["unstarted_rpcs"] == rejected >= 0
          and m["failed_rpcs"] == m["unfinished_rpcs"] == m["timeouts"] == 0
          and m["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {}),
          "RPC counts or outcomes")
    check(not job["gap_ms"] or rejected > 0, "expected a slow-peer rejection")
    for key in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
        dist = m[key]
        hist = dist["histogram"]
        check(hist["total_count"] == sum(b["count"] for b in hist["buckets"]) == ok and
              0 < dist["p50_nanos"] <= dist["p99_nanos"] <= dist["max_nanos"] <= m["duration_nanos"],
              "latency population or ordering")
    check(math.isclose(ok * 1e9 / m["duration_nanos"], m["throughput_qps"], rel_tol=1e-12),
          "successful throughput")
    return ok, rejected


def control(m, job):
    check(m["kind"] == "generator_control" and m["distribution"] == "constant" and
          (m["requested_tasks"], m["rate"], m["max_in_flight"], m["window_secs"]) ==
          (job["count"], job["rate"], 32, 15) and m["seed"] is None, "generator settings")
    check(not any(k.endswith("_rpcs") for k in m) and "throughput_qps" not in m and
          "e2e_latency_nanos" not in m, "endpoint fields in control")
    ok, rejected = m["completed_tasks"], m["rejected_tasks"]
    check(m["offered_tasks"] == ok + rejected == job["count"] and m["dispatched_tasks"] == ok > 0
          and rejected >= 0 and m["failed_tasks"] == m["unfinished_tasks"] == 0, "task counts")
    return ok, rejected


def replay(data, builds=BUILDS):
    check(data["binaries"] == builds and builds["base"] != builds["candidate"]
          and data["sources"] == sources(), "build or source mismatch")
    lines = []
    for row, job in zip(data["cells"], jobs(), strict=True):
        check(row["job"] == job, "workload, arm or order changed")
        m = row["metrics"]
        no_rpc = "control" in job
        elapsed = m["elapsed_nanos"] if no_rpc else m["duration_nanos"]
        check(elapsed >= (job["count"] - 1) * (10**9 // job["rate"]), "short schedule")
        check(m.get("first_unoffered_ns") is None and "offer_trace" not in m, "partial or traced")
        lag = m["scheduling_lag_nanos"]
        check(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= elapsed, "scheduling lag")
        cpu = row["process_cpu_seconds"]
        check(0 < cpu < math.inf, "client CPU")
        if no_rpc:
            ok, rejected = control(m, job)
            check("ready" not in row and "peer_cpu_seconds" not in row, "unexpected peer")
            label, extra = "control", ("-",) * 6
        else:
            ok, rejected = rpc(row, job)
            label = job["role"] + "->" + job["peer"]
            peer = row["peer_cpu_seconds"]
            check(0 < peer < math.inf, "peer CPU")
            end = m["e2e_latency_nanos"]
            p50, p99 = end["p50_nanos"], end["p99_nanos"]
            # These admission and tail checks alone cannot establish generator headroom.
            budget = ok * 100 >= 99 * job["count"] and p99 <= 5_000_000
            extra = (round(peer * 1000, 2), p50, p99, round(lag["p50"] * 100 / p50, 2),
                     round(lag["p99"] * 100 / p50, 2), budget)
        check(row["exit"] == int(rejected > 0), "exit status")
        lines.append((job["block"], job["rate"], label, job["arm"], ok, rejected,
                      round(ok * 1e9 / elapsed, 1), lag["p50"], lag["p99"], round(cpu * 1000, 2),
                      *extra))
    return lines


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=HERE / "cells.json.gz")
    parser.add_argument("--bin-dir", type=Path, help="pin local captures to base and candidate")
    args = parser.parse_args()
    data = json.loads(gzip.decompress(args.input.read_bytes()))
    print("block rate pair arm completed rejected completed/s lag50_ns lag99_ns client_cpu_ms "
          "peer_cpu_ms end50_ns end99_ns lag50_pct_of_end50 lag99_pct_of_end50 admission_tail_ok")
    for line in replay(data, binaries(args.bin_dir) if args.bin_dir else BUILDS):
        print(*line)
