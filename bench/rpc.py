#!/usr/bin/env python3
"""Compare native gRPC and Tonic over loopback with Prost on both endpoints."""
import argparse
import csv
from pathlib import Path
import runpy
from statistics import median
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
SHAPES = [("unary", 1), *(("server_stream", n) for n in (2, 4, 8, 128))]


def measure(run, options, directory, client, server, binary, shape, messages, block):
    cell = dict(pair=(client, "prost", server, "prost"), shape=shape, stream_messages=messages,
                payload_bytes=1024, connections=1, in_flight=8, compression="identity",
                tls=False, repeat=block)
    n = 256 if messages == 128 else 1024
    counts = [n, 2 * n] if options.allocation_counts else [options.calls or 16 * n]
    totals = {}
    for count in reversed(counts) if block % 2 else counts:
        options.rpc_count = count
        path = directory / str(count)
        report = run(options, cell, path, server_binary=binary)
        if not report["passed"]:
            raise RuntimeError(f"{path}: {report.get('error')}")
        if options.allocation_counts:
            totals[count] = report["allocation_totals"]["server"]
        else:
            metrics = report["metrics"]
            latency = metrics["e2e_latency_nanos"]
            return dict(calls=metrics["successful_rpcs"], rpc_s=metrics["throughput_qps"],
                        p50_ns=latency["p50_nanos"], p99_ns=latency["p99_nanos"],
                        server_cpu_s=report["server_cpu_during_client_seconds"],
                        client_cpu_s=report["client_lifetime_cpu_seconds"])
    # Subtraction removes fixed process and connection setup costs.
    return {k: (totals[2 * n][k] - totals[n][k]) / n for k in ("allocations", "requested_bytes")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="rpc-bench release binary")
    parser.add_argument("output", type=Path, help="new directory for endpoint logs and samples.csv")
    parser.add_argument("--before", type=Path, help="also measure a previous native server")
    parser.add_argument("--allocations", action="store_true", help="use separate allocation-counts builds")
    parser.add_argument("--replies", type=int, choices=[n for _, n in SHAPES],
                        help="limit the run to one response count (1 selects unary)")
    parser.add_argument("--calls", type=int, help="calls per timing block")
    args = parser.parse_args()
    if args.calls is not None and (args.allocations or not 1 <= args.calls <= 1_000_000):
        parser.error("--calls requires a timing run and 1 to 1,000,000 calls")
    current = args.binary.resolve(strict=True)
    baseline = args.before.resolve(strict=True) if args.before else None
    run = runpy.run_path(str(ROOT / "scripts/grpc-load-smoke.py"))["run_cell"]
    # Use one fixed client binary across server swaps, even across revisions.
    client_binary = baseline if args.allocations and baseline else current
    options = SimpleNamespace(duration=30, allocation_counts=args.allocations,
                              calls=args.calls, binary=client_binary)
    # The allocation comparison also keeps the Tonic server at the baseline.
    arms = [("native", "native", current), ("native", "tonic", client_binary)]
    if baseline:
        arms.insert(0, ("native", "before", baseline))
    if not args.allocations:
        arms.append(("tonic", "tonic", current))
    args.output.mkdir(parents=True, exist_ok=False)
    groups = {}
    with (args.output / "samples.csv").open("w", newline="") as out:
        writer = None
        for block in range(2 if args.allocations else 6):
            # Balance first/last position. Rotate the order between pairs of blocks.
            start = (block // 2) % len(arms)
            order = arms[start:] + arms[:start]
            if block % 2:
                order.reverse()
            for shape, messages in SHAPES:
                if args.replies is not None and messages != args.replies:
                    continue
                for client, server, binary in order:
                    directory = args.output / f"{block}-{messages}-{client}-{server}"
                    directory.mkdir()
                    transport = "native" if server == "before" else server
                    result = measure(run, options, directory, client, transport, binary, shape, messages, block)
                    row = dict(block=block, replies=messages, client=client, server=server, **result)
                    if writer is None:
                        writer = csv.DictWriter(out, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    out.flush()
                    groups.setdefault((messages, client, server), []).append(result)
    for key, samples in groups.items():
        print(*key, *(f"{k}={median(s[k] for s in samples):.2f}" for k in samples[0]))


if __name__ == "__main__":
    main()
