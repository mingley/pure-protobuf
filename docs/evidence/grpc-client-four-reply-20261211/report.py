"""Verify the fixed-server sweep and print every cell, including overloads."""

import argparse
import gzip
import hashlib
import json
import math
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
DRIVER = HERE.parent / "grpc-four-reply-offered-load-20261207"
sys.path.insert(0, str(DRIVER))
from screen import BURST_RATES, ROLES, schedule, warmup_calls

MODES = ("timing", "cpu", "alloc-client", "alloc-server")
BINARY = "35dd0f307e650167e8ec4e5dcaa7a68d899e412baa1b02b47b9e8d89fec5d2b7"
DRIVER_HASH = "195312b1458ee8c34c67973b32ffc8b465a67ee48d71e5d77da3a2f0aa4eb064"
WIRE, ALLOC = "wire_cpu.so", "allocation_count.so"
HOOKS = {
    WIRE: "7ba51d281003cae59db2c463a6fedb4f1769f65929ee35d1d35c3334961b8f36",
    ALLOC: "fe74e60f8e988aa896d8d7a6559fe5129c2485e3176d3792df6504e449ae060a",
}


def read(directory, mode):
    return json.loads(gzip.decompress((directory / f"{mode}.json.gz").read_bytes()))


def verify(doc, mode, binary=BINARY, hooks=HOOKS, driver=DRIVER_HASH):
    if not (doc["client_sha256"] == doc["server_sha256"] == binary and
            doc["driver_sha256"] == driver and doc["vary"] == "client" and doc["mode"] == mode):
        raise ValueError(f"{mode}: wrong binary, driver or endpoint")
    if (doc["workers"], doc["client_cpu"], doc["server_cpu"]) != (2, 1, 4):
        raise ValueError(f"{mode}: wrong CPU budget")
    cores = {(c["physical_package_id"], c["core_id"]) for c in doc["topology"].values()}
    if set(doc["topology"]) != {"1", "4"} or len(cores) != 2 or not {1, 4} <= set(doc["allowed"]):
        raise ValueError(f"{mode}: expected two distinct cores")
    client = [] if mode == "timing" else [WIRE]
    if mode == "alloc-client":
        client.append(ALLOC)
    server = [ALLOC] if mode == "alloc-server" else []
    if doc["hooks_sha256"] != {k: hooks[k] for k in client + server}:
        raise ValueError(f"{mode}: unexpected instrumentation")
    jobs = schedule(mode)
    if len(doc["cells"]) != len(jobs):
        raise ValueError(f"{mode}: expected {len(jobs)} cells")
    for i, (row, job) in enumerate(zip(doc["cells"], jobs), 1):
        def check(ok, reason):
            if not ok:
                raise ValueError(f"{mode} cell {i}: {reason}")

        check(tuple(row[k] for k in ("role", "block", "rate", "requested", "gap_ms", "mode")) == job,
              "wrong schedule slot")
        check(row["client_hooks"] == client and row["server_hooks"] == server, "wrong hook placement")
        verify_call(row, check)
        if mode == "timing":
            check("marks" not in row, "instrumented timing")
        else:
            verify_window(row, check)
    return doc["cells"]


def verify_sweeps(docs, **pins):
    captures = {}
    for mode in MODES:
        doc = docs[mode]
        for key in ("machine", "quota", "allowed", "clock_ticks_per_second", "topology"):
            if doc[key] != docs["timing"][key]:
                raise ValueError(f"{mode}: changed {key}")
        captures[mode] = verify(doc, mode, **pins)
    return captures


def verify_call(r, check, *, vary="client"):
    check(vary in ("client", "server"), "unknown endpoint")
    server, client = ("tonic", r["role"]) if vary == "client" else (r["role"], "native")
    m, ready = r["metrics"], r["server_ready"]
    gap, calls, ok = r["gap_ms"], r["requested"], m["successful_rpcs"]
    warm, rejected = warmup_calls(gap), m["queue_overflows"]
    payload = dict(payload_pattern="noise", payload_seed=7, payload_validation="full-body",
                   payload_request_bytes=1024, payload_response_bytes=1024)
    check(all(m[k] == v and ready[k] == str(v) for k, v in payload.items()), "payload mismatch")
    check(ready["transport"] == server and ready["response_channel_depth"] == "8" and
          ready["compression"] == "identity" and int(ready.get("reply_gap_ms", 0)) == gap and
          ready["addr"] == "127.0.0.1:" + ready["port"], "wrong server")
    common = ["--codec=prost", "--compression=identity", "--req-bytes=1024", "--resp-bytes=1024",
              "--payload-pattern=noise", "--payload-seed=7"]
    check(r["server_args"] == ["load-server", "--port=0", "--transport=" + server,
                              "--response-channel-depth=8", f"--reply-gap-ms={gap}", *common], "server args")
    check(r["client_args"] == [
        "load", "--transport=" + client, *common, "--shape=server_stream", "--stream-msgs=4",
        "--connections=1", "--max-in-flight=32", "--distribution=constant", f'--rate={r["rate"]}',
        f"--rpc-count={calls}", "--duration-secs=15", "--timeout-secs=2", f"--warmup-rpcs={warm}",
        "--first-response-latency", "--server_addr=" + ready["addr"]], "client args")
    check(m["warmup_successful_rpcs"] == r["warm"] == warm, "warmup")
    check(calls == m["offered_rpcs"] == ok + rejected and rejected == m["unstarted_rpcs"] >= 0 and
          ok == m["dispatched_rpcs"] == m["attempted_rpcs"] == m["completed_rpcs"] > 0, "population")
    check(m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0 and
          m["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {}) and
          r["client_exit"] == int(rejected > 0), "unexpected exit or RPC error")
    check(m["first_response_samples"] == ok, "first reply samples")
    elapsed = m["duration_nanos"]
    lag = m["scheduling_lag_nanos"]
    check(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= elapsed, "scheduling lag")
    for key in ("first_response_latency_nanos", "e2e_latency_nanos"):
        dist = m[key]
        check(dist["histogram"]["total_count"] == ok and
              0 <= dist["p50_nanos"] <= dist["p99_nanos"] <= dist["max_nanos"] <= elapsed, key)
    check(all(m["first_response_latency_nanos"][q] <= m["e2e_latency_nanos"][q]
              for q in ("p50_nanos", "p99_nanos", "max_nanos")), "first reply after completion")
    check(elapsed > 0 and math.isclose(m["throughput_qps"], ok * 1e9 / elapsed), "throughput")


def verify_window(r, check):
    marks, warm = r["marks"], r["warm"]
    end = warm + r["metrics"]["successful_rpcs"]
    check(r["selected_sockets"] == 1 and r["trailing_headers"] == end, "trailer count")
    check(len(marks) >= 2 and [p[0] for p in marks] == list(range(warm, end + 1, 128)), "checkpoints")
    for a, b in zip(marks, marks[1:]):
        check(len(a) == len(b) == 6 and all(b[i] > a[i] for i in (1, 2, 3)), "CPU clocks")
        if r["mode"] == "cpu":
            check(a[4:] == b[4:] == [0, 0], "unexpected allocation counter")
        else:
            check(b[4] > a[4] and b[5] > a[5], "allocation counter")


def in_budget(r):
    m = r["metrics"]
    return (m["successful_rpcs"] >= 0.99 * r["requested"] and
            m["failed_rpcs"] == m["timeouts"] == 0 and m["e2e_latency_nanos"]["p99_nanos"] <= 5_000_000)


def timing(r):
    m = r["metrics"]
    lag = m["scheduling_lag_nanos"]
    times = [lag["p50"], lag["p99"]] + [
        m[key][q] for key in ("first_response_latency_nanos", "e2e_latency_nanos")
        for q in ("p50_nanos", "p99_nanos")]
    return [round(m["throughput_qps"]), *(f"{v / 1e6:.3f}" for v in times),
            "paced" if r["gap_ms"] else "pass" if in_budget(r) else "miss"]


def costs(r):
    n, wall, client, server, count, size = (b - a for a, b in zip(r["marks"][0], r["marks"][-1]))
    if r["mode"] == "cpu":
        return [n, *(f"{t / (1000 * n):.2f}" for t in (client, server)),
                *(f"{t * 100 / wall:.1f}" for t in (client, server))]
    return [n, f"{count / n:.2f}", f"{size / n:.1f}"]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--results", type=Path, default=HERE)
    p.add_argument("--binary", type=Path, help="pin a local rebuild instead of the archived binary")
    p.add_argument("--hooks", type=Path, help="directory containing both locally rebuilt hooks")
    args = p.parse_args()
    if bool(args.binary) != bool(args.hooks):
        p.error("use --binary and --hooks together for a local rebuild")
    pins = {}
    if args.binary:
        def digest(path):
            return hashlib.sha256(path.read_bytes()).hexdigest()
        pins = dict(binary=digest(args.binary), hooks={k: digest(args.hooks / k) for k in HOOKS},
                    driver=digest(DRIVER / "screen.py"))
    captures = verify_sweeps({mode: read(args.results, mode) for mode in MODES}, **pins)
    for mode, cells in captures.items():
        label = {"timing": "successful/s lag_ms_p50 p99 first_ms_p50 p99 complete_ms_p50 p99 budget",
                 "cpu": "covered client_us server_us client_pct server_pct"}.get(mode, "covered allocs bytes")
        print(mode)
        print("block client gap_ms offered/s ok/total rejected throttles", label)
        for r in cells:
            m = r["metrics"]
            print(r["block"], r["role"], r["gap_ms"], r["rate"], f'{m["successful_rpcs"]}/{r["requested"]}',
                  m["queue_overflows"], r["cgroup"]["nr_throttled"],
                  *(timing(r) if mode == "timing" else costs(r)))
    for role in ROLES:
        passed = [rate for rate in BURST_RATES if all(in_budget(r) for r in captures["timing"]
                                                      if r["role"] == role and r["rate"] == rate)]
        print(role, "rates passing in both burst blocks:", passed)


if __name__ == "__main__":
    main()
