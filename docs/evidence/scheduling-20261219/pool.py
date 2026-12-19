"""Compare one and four client connections with all four native and Tonic pairs."""
import argparse
from contextlib import contextmanager
import csv
import fcntl
import hashlib
from itertools import product
import json
import os
from pathlib import Path
import random
from runpy import run_path
from types import SimpleNamespace

ENDPOINTS = ("native", "tonic")
TREATMENTS = list(product(ENDPOINTS, ENDPOINTS, (1, 4)))
ORDER = (0, 1, 7, 2, 6, 3, 5, 4)


@contextmanager
def exclusive(path):
    if path is None:
        yield
    else:
        with path.open("a") as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            yield


def cell_for(block, cpus, shape, messages, connections):
    side = (block // 2) % 2
    return dict(shape=shape, stream_messages=messages, payload_bytes=1024, in_flight=8,
                connections=connections, workers=2, tls=False, compression="identity", noise=False,
                warmup_rpcs=64, direct_replies=False, first_response=False, repeat=block,
                server_cpus=cpus[side], client_cpus=cpus[1 - side])


def trace_connections(args, smoke):
    # A separate invocation checks connection setup without publishing traced rates.
    with (args.output / "connections.csv").open("x", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(["client", "server", "pool", "calls", "connect", "accepted"])
        for client, server, pool in TREATMENTS:
            cell = cell_for(0, args.cpus, "unary", 1, pool)
            cell["pair"] = (client, "prost", server, "prost")
            opts = SimpleNamespace(binary=args.binary, rpc_count=512, duration=60, strace=args.strace)
            directory = args.output / f"trace-{client}-{server}-{pool}"
            with exclusive(args.lock):
                result = smoke["run_cell"](opts, cell, directory)
            if not result["passed"]:
                raise ValueError(f"{directory}: {result.get('error')}")
            counts = result["syscall_totals"]
            attempts = counts["client"]["syscall_counts"]["connect"]["calls"]
            accepts = counts["server"]["syscall_counts"]["accept4"]
            connected = accepts["calls"] - accepts["errors"]
            writer.writerow([client, server, pool, opts.rpc_count, attempts, connected])
            out.flush()
            if attempts != pool or connected != pool:
                raise ValueError(f"unexpected connection count in {directory}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    parser.add_argument("--lock", type=Path)
    parser.add_argument("--strace", type=Path, help="check connection counts instead of timing")
    args = parser.parse_args()
    a, b = (list(map(int, group.split(","))) for group in args.cpus)
    if (len(a) != 2 or len(b) != 2 or len(set(a + b)) != 4
            or not set(a + b).issubset(os.sched_getaffinity(0))):
        parser.error("select two disjoint pairs of available CPUs")
    args.binary = args.binary.resolve(strict=True)
    args.output.mkdir(parents=True)
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()
    (args.output / "sha256").write_text(digest + "\n")
    smoke = run_path("scripts/grpc-load-smoke.py")
    if args.strace:
        return trace_connections(args, smoke)
    bench = run_path("bench/rpc.py")
    verify = run_path("bench/tables.py")["verify_rpc"]
    for n in (1, 4):
        (args.output / str(n)).mkdir()
    work = [(s, n) for s, sizes in bench["SHAPES"].items() for n in sizes]
    for block in range(8):
        for shape, messages in random.Random(325 + block).sample(work, len(work)):
            with exclusive(args.lock):
                for position, offset in enumerate(ORDER):
                    client, server, pool = TREATMENTS[(offset + block) % 8]
                    cell = cell_for(block, args.cpus, shape, messages, pool)
                    pair = (client, "prost", server, "prost")
                    samples = args.output / str(pool) / "samples.csv"
                    folder = samples.parent / f"{block}-{shape}-{messages}-{client}-{server}"
                    folder.mkdir()
                    calls = bench["volume"](cell)
                    opts = SimpleNamespace(calls=calls, allocations=False, copy_client=None)
                    result = bench["measure"](smoke["run_cell"], opts, folder, args.binary,
                                              args.binary, dict(cell, pair=pair))
                    report = json.loads((folder / str(calls) / "run.json").read_text())
                    usage = report["client_rusage"]
                    row = dict(client=client, client_codec="prost", server=server, server_codec="prost",
                               **cell, **result, **usage, position=position)
                    verify(smoke["validate_metrics"], samples, {k: str(v) for k, v in row.items()}, calls)
                    with samples.open("a", newline="") as file:
                        writer = csv.DictWriter(file, fieldnames=row, lineterminator="\n")
                        if not file.tell():
                            writer.writeheader()
                        writer.writerow(row)
            print(block, shape, messages, flush=True)


if __name__ == "__main__":
    main()
