"""Audit every rejection in constant-rate runs. Traced runs cannot qualify latency."""
import argparse
import csv
import json
import os
import random
import shlex
import subprocess
from itertools import product
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace

COUNT, RATE, LIMIT = 10_240, 6_500, 128
GROUPS = ("full_at_due", "admitted_after_due", "admission_overlapped_due")
STARTS = ("none_started", "some_started", "all_started", "concurrent_start")


def flagged(path, binary, option):
    # Keep tracing and the deliberately slow control outside the timing driver.
    path.write_text(f'#!/bin/sh\nexec {shlex.quote(str(binary))} "$@" {option}\n')
    path.chmod(0o700)
    return path


def throttles():
    try:
        return int(dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"])
    except (OSError, KeyError):
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--server", type=Path, help="hold this server binary fixed")
    parser.add_argument("--trace-overflow", action="store_true",
                        help="retain active calls at the first rejected offer")
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    parser.add_argument("--blocks", type=int, default=2, choices=(2, 4, 6))
    args = parser.parse_args()
    run = run_path("scripts/grpc-load-smoke.py")["run_cell"]
    binary, server = args.binary.resolve(strict=True), (args.server or args.binary).resolve(strict=True)
    out = args.output.resolve()
    out.mkdir(parents=True)
    flags = "--trace-offers=32" + (" --trace-overflow" if args.trace_overflow else "")
    options = SimpleNamespace(binary=flagged(out / "trace", binary, flags),
                              rpc_count=COUNT, duration=60, allocation_counts=False)
    slow = flagged(out / "slow", server, "--reply-gap-ms=10")
    peers = ("native", "tonic")
    with (out / "admission.csv").open("x", newline="") as f:
        rows = csv.writer(f, lineterminator="\n")
        rows.writerow(["block", "client", "server", "gap_ms", "client_cpus", "server_cpus",
                       "exit", "offered", "rejected", "completed", "throttles", "client_cpu_s",
                       "server_cpu_s", "lag_p50_ns", "lag_p99_ns", "lag_max_ns",
                       "e2e_p50_ns", "service_max_ns", *[f"{g}_{s}" for g in GROUPS for s in STARTS]])
        for block in range(args.blocks):
            sc, cc = args.cpus if block % 2 == 0 else reversed(args.cpus)
            pairs = [(c, s, 0) for c, s in product(peers, repeat=2)] + [("control", "", 0)]
            random.Random(11 + block).shuffle(pairs)
            if block == 0:
                pairs.extend((c, "tonic", 10) for c in peers)
            for client, peer, gap in pairs:
                path = out / f"{block}-{client}-{peer}-{gap}"
                before = throttles()
                if not peer:
                    path.mkdir()
                    cmd = ["taskset", "-c", cc, binary, "load-control", "--distribution=constant",
                           f"--rate={RATE}", f"--rpc-count={COUNT}", f"--max-in-flight={LIMIT}",
                           "--duration-secs=60"]
                    start = os.times()
                    proc = subprocess.run(cmd, env=dict(os.environ, TOKIO_WORKER_THREADS="2"),
                                          capture_output=True, timeout=75)
                    end = os.times()
                    (path / "metrics.json").write_bytes(proc.stdout)
                    (path / "stderr").write_bytes(proc.stderr)
                    cpu = end.children_user + end.children_system - start.children_user - start.children_system
                    m = json.loads(proc.stdout)
                    code, server_cpu = proc.returncode, ""
                    offered, rejected, completed = (m[k+"_tasks"] for k in ("offered", "rejected", "completed"))
                    counts = [""] * (len(GROUPS) * len(STARTS))
                    ok = not m["failed_tasks"] and not m["unfinished_tasks"] and m["dispatched_tasks"] == completed
                else:
                    cell = dict(pair=(client, "prost", peer, "prost"), shape="server_stream",
                                payload_bytes=1024, stream_messages=4, in_flight=LIMIT, connections=1,
                                workers=2, tls=False, compression="identity", warmup_rpcs=32, rate=RATE,
                                repeat=block, server_cpus=sc, client_cpus=cc, first_response=True)
                    r = run(options, cell, path, server_binary=slow if gap else server)
                    m = json.loads((path / "metrics.json").read_text())
                    code = r["client_exit_code"]
                    cpu, server_cpu = r["client_lifetime_cpu_seconds"], r["server_cpu_during_client_seconds"]
                    offered, rejected, completed = m["offered_rpcs"], m["queue_overflows"], m["completed_rpcs"]
                    trace = m["offer_trace"]
                    counts = [trace["rejections"][g][s] for g in GROUPS for s in STARTS]
                    ok = (trace["omitted"] + len(trace["offers"]) == offered and sum(counts) == rejected
                          and m["dispatched_rpcs"] == completed == m["successful_rpcs"]
                          and rejected == m["unstarted_rpcs"] and m["warmup_successful_rpcs"] == 32
                          and m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0
                          and r.get("server_exit_before_teardown") is None and r["passed"] == (rejected == 0))
                after = throttles()
                delta = "" if None in (before, after) else after - before
                lag = m["scheduling_lag_nanos"]
                rows.writerow([block, client, peer, gap, cc, sc, code, offered, rejected, completed, delta,
                               round(cpu, 4), server_cpu, lag["p50"], lag["p99"], lag["max"],
                               (m.get("e2e_latency_nanos") or {}).get("p50_nanos"),
                               (m.get("service_latency_nanos") or {}).get("max_nanos"), *counts])
                f.flush()
                if not (ok and offered == COUNT == rejected + completed
                        and m.get("first_unoffered_ns") is None and code == int(rejected > 0)):
                    raise ValueError(f"inconsistent or incomplete run in {path}")


if __name__ == "__main__":
    main()
