#!/usr/bin/env python3
"""Swap one endpoint at a time in a fixed-count gRPC loopback comparison."""
import argparse
import csv
import itertools
from pathlib import Path
import runpy
from statistics import median
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
REPLIES = (1, 2, 4, 8, 64, 128)
SHAPES = {
    "unary": (1,),
    "server_stream": (2, 4, 8, 128),
    "client_stream": (8, 128),
    "bidi": (8,),
    "bidi_pipelined": (128,),
}


def volume(cell):
    # Limit the longest exchanges and CPU-heavy gzip cases.
    messages = cell["stream_messages"]
    budget = 24 if cell["compression"] == "gzip" else 96 if cell["tls"] else 384
    by_size = budget * 1024**2 // max(1, cell["payload_bytes"] * messages)
    by_count = (16_384 if cell["shape"] == "bidi" else 262_144) // messages
    return max(6 * cell["in_flight"], min(16_384, by_size, by_count))


def latency_sample(metrics, name, count):
    latency = metrics.get(f"{name}_latency_nanos")
    if not latency or latency["histogram"]["total_count"] != count:
        raise ValueError(f"incomplete {name} latency sample")
    return latency


def check_reassembly(cell, calls, frames):
    # A nonempty StreamingOutputCallResponse has a Payload containing
    # one bytes field. Each wrapper contributes a one-byte tag and LEN.
    size = cell["payload_bytes"]
    if cell["shape"] != "server_stream" or cell["compression"] != "identity" or not size:
        return
    for _ in range(2):
        size += 1 + (size.bit_length() + 6) // 7
    messages = calls * cell["stream_messages"]
    sliced = frames["chunk_slice_bytes"]
    total = frames["carry_bytes"] + sliced
    # An envelope split over two DATA frames can reach carry even when
    # its entire payload is subsequently sliced from one frame.
    if (frames["chunk_slices"] > messages or sliced != frames["chunk_slices"] * size
            or not messages * size <= total <= messages * (size + 5)):
        raise ValueError("reassembly counters do not cover the expected response bytes")


def measure(run, args, directory, client, server, cell):
    n = args.calls or volume(cell)
    if args.allocations:
        n = min(n, 256 if cell["stream_messages"] == 128 else 1024)
    counts = [n, 2 * n] if args.allocations else [n]
    totals = {}
    for count in reversed(counts) if cell["repeat"] % 2 else counts:
        options = SimpleNamespace(binary=client, rpc_count=count, duration=60,
                                  allocation_counts=args.allocations)
        path = directory / str(count)
        report = run(options, cell, path, server_binary=server)
        if not report["passed"]:
            raise RuntimeError(f"{path}: {report.get('error')}")
        if args.allocations:
            totals[count] = report["allocation_totals"]
            continue
        metrics = report["metrics"]
        latency = latency_sample(metrics, "e2e", count)
        if cell["first_response"]:
            if metrics.get("first_response_samples") != count:
                raise ValueError(f"{path}: incomplete first response sample")
            first = latency_sample(metrics, "first_response", count)
        if args.copy_client:
            frames = metrics.get("client_frame_counts", {})
            fields = ("carry_calls", "carry_bytes", "chunk_slices", "chunk_slice_bytes")
            if (not isinstance(frames, dict) or frames.get("scope") != "process_including_warmup"
                    or metrics.get("warmup_successful_rpcs", 0)
                    or any(type(frames.get(k)) is not int or frames[k] < 0 for k in fields)):
                raise ValueError(f"{path}: expected copy-counts client without warmup")
            check_reassembly(cell, count, frames)
            return dict(calls=count, **{k: frames[k] for k in fields})
        if "client_frame_counts" in metrics:
            raise ValueError("use an uninstrumented client for timing")
        result = dict(rpc_s=metrics["throughput_qps"], p50_ns=latency["p50_nanos"],
                      p99_ns=latency["p99_nanos"],
                      server_cpu_s=report["server_cpu_during_client_seconds"],
                      client_cpu_s=report["client_lifetime_cpu_seconds"])
        if cell["first_response"]:
            result["first_p50_ns"] = first["p50_nanos"]
            result["first_p99_ns"] = first["p99_nanos"]
        return dict(calls=count, **result)
    # Subtract startup and connection setup separately for each endpoint.
    return dict(calls=n, **{
        f"{side}_{key}": (totals[2 * n][side][key] - totals[n][side][key]) / n
        for side in ("client", "server") for key in ("allocations", "requested_bytes")
    })


def workloads(args):
    if args.uploads is not None:
        return [("client_stream", args.uploads)]
    if args.replies is not None:
        return [("unary" if args.replies == 1 else "server_stream", args.replies)]
    shapes = [args.shape] if args.shape else SHAPES
    if args.direct_replies or args.first_response:
        shapes = ["server_stream"]
    return [(shape, n) for shape in shapes for n in SHAPES[shape]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="rpc-bench release binary")
    parser.add_argument("output", type=Path, help="new directory for endpoint logs and samples.csv")
    parser.add_argument("--before", type=Path, help="add a previous native build as client and server")
    counters = parser.add_mutually_exclusive_group()
    counters.add_argument("--allocations", action="store_true", help="use allocation-counts builds")
    counters.add_argument("--copy-client", type=Path,
                          help="hold one native copy-counts client fixed and record reassembly instead of time")
    parser.add_argument("--native-codec", default="prost", choices=["prost", "pbrs"])
    parser.add_argument("--tonic-codec", default="prost", choices=["prost", "pbrs"])
    parser.add_argument("--calls", type=int, help="calls per block")
    parser.add_argument("--rate", type=int, help="constant offers per second for a fixed-count timing run")
    parser.add_argument("--blocks", type=int)
    parser.add_argument("--warmup-rpcs", type=int, default=0,
                        help="untimed calls before each sample, included in endpoint CPU")
    parser.add_argument("--cpus", nargs=2, metavar=("A", "B"),
                        help="two disjoint CPU lists, e.g. 0,1 2,3. Swap after each pair of blocks")
    parser.add_argument("--workers", type=int, default=2, help="Tokio threads per endpoint")
    parser.add_argument("--bytes", type=int, default=1024, help="requested payload size")
    parser.add_argument("--in-flight", type=int, default=8)
    parser.add_argument("--connections", type=int, default=1)
    parser.add_argument("--noise", action="store_true", help="verify deterministic payload bytes on both peers")
    parser.add_argument("--tls", action="store_true")
    parser.add_argument("--gzip", action="store_true")
    selector = parser.add_mutually_exclusive_group()
    selector.add_argument("--shape", choices=SHAPES)
    selector.add_argument("--uploads", type=int, choices=SHAPES["client_stream"],
                          help="request count for one client-streaming case")
    selector.add_argument("--replies", type=int, choices=REPLIES,
                          help="server reply count (1 selects unary)")
    parser.add_argument("--direct-replies", action="store_true", help="pull server replies without a queue")
    parser.add_argument("--first-response", action="store_true", help="time the first decoded server reply")
    args = parser.parse_args()
    if args.calls is not None and (args.allocations or not 1 <= args.calls <= 1_000_000):
        parser.error("--calls requires 1 to 1,000,000 calls without allocation counts")
    if args.rate is not None and (args.rate <= 0 or args.copy_client or not args.calls
                                  or args.calls > 60 * args.rate):
        parser.error("--rate requires positive timing offers and --calls within the 60 s schedule")
    if args.blocks is None:
        args.blocks = 2 if args.allocations else 6
    if min(args.workers, args.blocks, args.in_flight, args.connections) < 1 or args.bytes < 0:
        parser.error("counts must be positive and --bytes must be nonnegative")
    if not 0 <= args.warmup_rpcs <= 10_000:
        parser.error("--warmup-rpcs requires a count in 0..10000")
    if args.copy_client and args.warmup_rpcs:
        parser.error("--copy-client counts the whole process and requires zero warmup")
    if args.direct_replies and "pbrs" in (args.native_codec, args.tonic_codec):
        parser.error("--direct-replies requires Prost on both endpoints")
    if args.cpus:
        try:
            a, b = ([int(cpu) for cpu in group.split(",")] for group in args.cpus)
        except ValueError:
            parser.error("--cpus needs two comma-separated lists of CPU numbers")
        if len(a) != len(b) or len(set(a + b)) != len(a + b) or min(a + b) < 0:
            parser.error("--cpus needs two equal-sized lists of distinct nonnegative CPUs")
    if args.first_response or args.direct_replies:
        if args.uploads or args.shape not in (None, "server_stream") or args.replies == 1:
            parser.error("direct and first-response runs require server streaming")
        if args.allocations and args.first_response:
            parser.error("use a timing run for --first-response")

    current = args.binary.resolve(strict=True)
    peers = {"native": ("native", args.native_codec, current), "tonic": ("tonic", args.tonic_codec, current)}
    if args.before:
        peers["before"] = ("native", args.native_codec, args.before.resolve(strict=True))
    clients = peers
    if args.copy_client:
        clients = {"native": ("native", args.native_codec, args.copy_client.resolve(strict=True))}
    pairs = list(itertools.product(clients, peers))
    run = runpy.run_path(str(ROOT / "scripts/grpc-load-smoke.py"))["run_cell"]
    args.output.mkdir(parents=True, exist_ok=False)
    groups = {}
    with (args.output / "samples.csv").open("w", newline="") as out:
        writer = None
        for block in range(args.blocks):
            # Reverse every other block and rotate the next pair of blocks.
            start = (block // 2) % len(pairs)
            order = pairs[start:] + pairs[:start]
            if block % 2:
                order.reverse()
            for shape, n in workloads(args):
                for client, server in order:
                    ct, cc, cb = clients[client]
                    st, sc, sb = peers[server]
                    directory = args.output / f"{block}-{shape}-{n}-{client}-{server}"
                    directory.mkdir()
                    cell = dict(shape=shape, stream_messages=n, payload_bytes=args.bytes,
                                in_flight=args.in_flight, connections=args.connections,
                                compression="gzip" if args.gzip else "identity", tls=args.tls,
                                workers=args.workers, noise=args.noise, warmup_rpcs=args.warmup_rpcs,
                                direct_replies=args.direct_replies,
                                first_response=args.first_response, repeat=block)
                    if args.rate:
                        cell["rate"] = args.rate
                    if args.cpus:
                        side = (block // 2) % 2
                        cell.update(server_cpus=args.cpus[side], client_cpus=args.cpus[1 - side])
                    result = measure(run, args, directory, cb, sb, dict(cell, pair=(ct, cc, st, sc)))
                    row = dict(client=client, client_codec=cc, server=server, server_codec=sc, **cell, **result)
                    if writer is None:
                        writer = csv.DictWriter(out, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    out.flush()
                    groups.setdefault((shape, n, client, server), []).append(result)
    for key, samples in groups.items():
        print(*key, *(f"{k}={median(s[k] for s in samples):.2f}" for k in samples[0]))


if __name__ == "__main__":
    main()
