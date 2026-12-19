"""Offer a fixed schedule to every client/server pair and keep incomplete cells."""
import argparse
import csv
import json
from itertools import permutations
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    args = parser.parse_args()
    peers = {"before": args.before.resolve(strict=True), "native": args.current.resolve(strict=True)}
    # Freeze Tonic on the older executable for both directions.
    peers["tonic"] = peers["before"]
    run = run_path("scripts/grpc-load-smoke.py")["run_cell"]
    args.output.mkdir(parents=True)
    with (args.output / "scheduled.csv").open("x", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(["rate", "block", "client", "server", "client_cpus", "server_cpus",
                      "offered", "completed", "rejected", "exit", "client_cpu_s", "server_cpu_s",
                      "lag_p50_ns", "lag_p99_ns", "lag_max_ns", "first_p99_ns",
                      "p50_ns", "p90_ns", "p95_ns", "p99_ns", "p999_ns"])
        # Each client visits every position with each CPU assignment.
        # For each client, all six orders of the three servers are used.
        for block, order in enumerate(permutations(peers)):
            even = sum(a > b for i, a in enumerate(order) for b in order[i+1:]) % 2 == 0
            sc, cc = args.cpus if even else reversed(args.cpus)
            rates = [(3250, 5120), (6500, 10240)]
            for rate, calls in rates if even else reversed(rates):
                for client in order:
                    for server in reversed(order):
                        cell = dict(pair=("tonic" if client == "tonic" else "native", "prost",
                                          "tonic" if server == "tonic" else "native", "prost"),
                                    shape="server_stream", payload_bytes=1024, stream_messages=4,
                                    in_flight=128, connections=1, workers=2, tls=False, rate=rate,
                                    compression="identity", warmup_rpcs=32, repeat=block,
                                    server_cpus=sc, client_cpus=cc, first_response=True)
                        options = SimpleNamespace(binary=peers[client], rpc_count=calls,
                                                  duration=60, allocation_counts=False)
                        path = args.output / f"{block}-{rate}-{client}-{server}"
                        r = run(options, cell, path, server_binary=peers[server])
                        m = json.loads((path / "metrics.json").read_text())
                        missed = m["queue_overflows"]
                        done = m["completed_rpcs"]
                        if not (r["server_exit_before_teardown"] is None
                                and r["client_exit_code"] == int(missed > 0)
                                and r["passed"] == (missed == 0)
                                and m["warmup_successful_rpcs"] == 32
                                and m["offered_rpcs"] == calls == missed + done
                                and "first_unoffered_ns" not in m and "offer_trace" not in m
                                and m["unstarted_rpcs"] == missed
                                and m["status_errors"] == ({"QUEUE_OVERFLOW": missed} if missed else {})
                                and done == m["successful_rpcs"] == m["dispatched_rpcs"]
                                and done == m["first_response_samples"]
                                and m["unfinished_rpcs"] == m["failed_rpcs"] == m["timeouts"] == 0):
                            raise ValueError(f"inconsistent accounting in {path}")
                        lag = m["scheduling_lag_nanos"]
                        times = [""] * 6
                        if not missed:
                            first, end = m["first_response_latency_nanos"], m["e2e_latency_nanos"]
                            if any(t["histogram"]["total_count"] != calls for t in [first, end]):
                                raise ValueError(f"incomplete histograms in {path}")
                            times = [first["p99_nanos"]] + [
                                end[p + "_nanos"] for p in ("p50", "p90", "p95", "p99", "p999")]
                        out.writerow([rate, block, client, server, cc, sc, calls, done, missed,
                                      r["client_exit_code"], r["client_lifetime_cpu_seconds"],
                                      r["server_cpu_during_client_seconds"],
                                      lag["p50"], lag["p99"], lag["max"], *times])
                        f.flush()


if __name__ == "__main__":
    main()
