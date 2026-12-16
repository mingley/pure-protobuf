#!/usr/bin/env python3
"""Score one complete rotating SX client run against one server."""

import argparse
from itertools import product
import json
import math
from pathlib import Path

CASES = list(product(("h2c", "tls"), ("pingpong", "saturated"), ("unary", "stream")))
CLIENTS = ("pbrs", "tonic", "loadgen")
ALLOC_FIELDS = {
    "allocs_per_call", "alloc_bytes_per_call",
    "client_allocs_per_call", "client_alloc_bytes_per_call",
}


def schedule():
    for i in range(3):
        for case in CASES:
            for client in CLIENTS[i:] + CLIENTS[:i]:
                yield case, client, "time", str(i + 1)
    for case in CASES:
        for client in ("tonic", "pbrs"):
            yield case, client, "alloc", "1"


def positive(row, field):
    value = row.get(field)
    if type(value) not in (int, float) or not math.isfinite(value) or value <= 0:
        raise ValueError(f"invalid {field}")
    return value


def validate(row, key, server):
    (transport, load, kind), client, phase, rep = key
    if "client_thread" in row:
        raise ValueError("keep scheduler diagnostics out of the main timing results")
    generated = client != "loadgen"
    conns, depth = (1, 1) if load == "pingpong" else (16, 8)
    expected = {
        "impl": server, "cores": "1", "transport": transport, "load": load,
        "kind": kind, "pass": phase, "rep": rep, "errors": 0,
        "in_flight": conns * depth,
    }
    if generated:
        expected.update(client=client, threads=1, conns=conns, depth=depth, warmup=2,
                        payload_bytes=54, framed_bytes_per_direction=59)
    elif "client" in row:
        raise ValueError("expected raw h2 generator")
    for name, target in expected.items():
        if isinstance(row.get(name), bool) or row.get(name) != target:
            raise ValueError(f"expected {name}={target}")
    window = 5 if phase == "time" else 3
    seconds = positive(row, "seconds")
    if not window <= seconds <= window + 0.5:
        raise ValueError("wrong measurement window")
    calls = positive(row, "calls")
    rate = positive(row, "calls_per_s")
    # SX prints whole exchanges/s, milliseconds for duration and rounded CPU.
    if type(calls) is not int or not math.isclose(
        calls / seconds, rate, rel_tol=1e-9 if generated else 0.0002, abs_tol=0 if generated else 0.51
    ):
        raise ValueError("inconsistent rate")
    latencies = [positive(row, f"p{q}_us") for q in (50, 99, 999)]
    if latencies != sorted(latencies):
        raise ValueError("out-of-order percentiles")
    cpu = positive(row, "loadgen_cpu_s")
    for side in (("client", "server") if generated else ("server",)):
        positive(row, side + "_rss_kb")
        positive(row, side + "_hwm_kb")
        cost = positive(row, side + "_cpu_us_per_call")
        ticks = cpu if side == "client" else positive(row, "server_cpu_s")
        if not math.isclose(cost, ticks * 1e6 / calls, abs_tol=1e-9 if generated else 0.00051):
            raise ValueError(f"inconsistent {side} CPU")
    if phase == "alloc":
        for field in ALLOC_FIELDS:
            positive(row, field)
    elif ALLOC_FIELDS.intersection(row):
        raise ValueError("instrumented timing row")


def read(rows, server):
    keys = list(schedule())
    if len(rows) != len(keys):
        raise ValueError(f"expected {len(keys)} rows, got {len(rows)}")
    # Legacy exports can omit all starts. SX tags every client, including raw h2.
    tagged = any(isinstance(row, dict) and "start" in row for row in rows)
    earliest = 0
    data = {}
    for i, (key, row) in enumerate(zip(keys, rows), 1):
        if not isinstance(row, dict):
            raise ValueError(f"row {i} must be an object")
        try:
            validate(row, key, server)
            if tagged:
                tag = str(row.get("start", ""))
                if not tag.isascii() or not tag.isdecimal():
                    raise ValueError("missing or invalid start tag")
                start = int(tag)
                if start < earliest:
                    raise ValueError("start precedes the end of the previous sample")
                # run-call.sh uses date +%s. Count only whole measured seconds,
                # allowing for rounding, warmup and arbitrary pauses between runs.
                earliest = start + math.floor(row["seconds"])
        except ValueError as error:
            raise ValueError(f"row {i}: {error}") from error
        data[key] = row
    return data


def median(data, case, client):
    rows = [data[case, client, "time", rep] for rep in ("1", "2", "3")]
    return sorted(rows, key=lambda r: r["calls_per_s"])[1]


def report(data):
    print("| Transport | Load | RPC | pbrs/s | Tonic/s | Raw h2/s | vs Tonic | p50 µs | p99 µs | CPU µs | Allocs |")
    print("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for case in CASES:
        a, b, raw = (median(data, case, client) for client in CLIENTS)
        rates = [r["calls_per_s"] for r in (a, b, raw)]
        fields = [*case, *(f"{v:,.0f}" for v in rates), f"{rates[0] / rates[1]:.3f}×"]
        for field in ("p50_us", "p99_us", "client_cpu_us_per_call"):
            fields.append(f"{a[field]:.2f} / {b[field]:.2f}")
        alloc = [data[case, c, "alloc", "1"]["client_allocs_per_call"] for c in CLIENTS[:2]]
        fields.append(" / ".join(f"{v:.2f}" for v in alloc))
        print("| " + " | ".join(fields) + " |")


def diagnostics(data):
    print()
    print("| Transport | Load | RPC | Wins vs Tonic | Wins vs raw | vs Tonic range | Server CPU % | Client bytes | Peak KiB |")
    print("|---|---|---|---:|---:|---:|---:|---:|---:|")
    for case in CASES:
        ratios = []
        raw_wins = 0
        for rep in ("1", "2", "3"):
            a, b, raw = [data[case, c, "time", rep]["calls_per_s"] for c in CLIENTS]
            ratios.append(a / b)
            raw_wins += a > raw
        runs = [median(data, case, c) for c in CLIENTS]
        fields = [
            *case, f"{sum(r > 1 for r in ratios)}/3", f"{raw_wins}/3",
            f"{min(ratios):.3f}–{max(ratios):.3f}×",
            " / ".join(f"{100 * r['server_cpu_s'] / r['seconds']:.1f}" for r in runs),
            " / ".join(f"{data[case, c, 'alloc', '1']['client_alloc_bytes_per_call']:,.1f}" for c in CLIENTS[:2]),
            " / ".join(f"{r['client_hwm_kb']:,}" for r in runs[:2]),
        ]
        print("| " + " | ".join(fields) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--server", default="tonic", choices=("tonic", "go", "cpp-callback"))
    args = parser.parse_args()
    try:
        data = read([json.loads(line) for line in args.input.read_text().splitlines()], args.server)
        report(data)
        diagnostics(data)
    except (OSError, ValueError, OverflowError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
