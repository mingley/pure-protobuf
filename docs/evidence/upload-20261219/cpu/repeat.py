"""Repeat two unmodified RPC clients against one fixed native server on Linux."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import random
from runpy import run_path
from types import SimpleNamespace

WORK = [("unary", 1, 32768), ("client_stream", 8, 32768), ("bidi_pipelined", 128, 4096)]
ORDERS = ("ABBA", "BABA", "BAAB", "AABB", "BBAA", "ABAB")
EXTRA = [("server_stream", 128, 4096), ("client_stream", 128, 4096), ("bidi", 8, 8192)]
# Each client × worker combination follows every other once per CPU assignment.
WORKER_ORDERS = ("ABba", "BaAb", "abBA", "bAaB")


def throttled():
    fields = dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())
    return int(fields["nr_throttled"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    parser.add_argument("--vary-client-workers", action="store_true")
    args = parser.parse_args()
    first, second = [set(map(int, group.split(","))) for group in args.cpus]
    if len(first) != 2 or len(second) != 2 or first & second or not first | second <= os.sched_getaffinity(0):
        parser.error("supply two disjoint pairs of available CPUs")
    clients = {"A": args.before.resolve(strict=True), "B": args.current.resolve(strict=True)}
    hashes = {key: hashlib.sha256(path.read_bytes()).hexdigest() for key, path in clients.items()}
    if hashes["A"] == hashes["B"]:
        parser.error("expected two different releases")
    smoke = run_path("scripts/grpc-load-smoke.py")
    measure = run_path("bench/rpc.py")["measure"]
    verify = run_path("bench/tables.py")["verify_rpc"]
    args.output.mkdir(parents=True)
    (args.output / "hashes.json").write_text(json.dumps(hashes, indent=2) + "\n")
    out = args.output / "samples.csv"
    orders = WORKER_ORDERS if args.vary_client_workers else ORDERS
    work = WORK + EXTRA if args.vary_client_workers else WORK
    with out.open("x", newline="") as file:
        writer = None
        for block in range(2 * len(orders)):
            sc, cc = args.cpus if block % 2 == 0 else reversed(args.cpus)
            order = orders[(block // 2 + 3 * (block % 2)) % len(orders)]
            for shape, messages, calls in random.Random(73 + block).sample(work, len(work)):
                for slot, treatment in enumerate(order):
                    key = treatment.upper()
                    repeat = 4 * block + slot
                    name = "before" if key == "A" else "native"
                    cell = dict(shape=shape, stream_messages=messages, payload_bytes=1024, in_flight=8,
                                connections=1, workers=2, tls=False, compression="identity", noise=False,
                                warmup_rpcs=64, direct_replies=False, first_response=False, repeat=repeat,
                                server_cpus=sc, client_cpus=cc)
                    if args.vary_client_workers:
                        cell["client_workers"] = 1 if treatment.islower() else 2
                    directory = args.output / f"{repeat}-{shape}-{messages}-{name}-before"
                    directory.mkdir()
                    options = SimpleNamespace(calls=calls, allocations=False, copy_client=None)
                    start = throttled()
                    result = measure(smoke["run_cell"], options, directory, clients[key],
                                     clients["A"], dict(cell, pair=("native", "prost") * 2))
                    delta = throttled() - start
                    report = json.loads((directory / str(calls) / "run.json").read_text())
                    if report["environment"]["TOKIO_WORKER_THREADS"] != "2":
                        raise ValueError("unexpected server configuration")
                    env = report.get("client_environment", report["environment"])
                    if env["TOKIO_WORKER_THREADS"] != str(cell.get("client_workers", 2)):
                        raise ValueError("unexpected client configuration")
                    usage = report["client_rusage"]
                    ticks = report["resource_samples"][-1]["client"]
                    for field in ("user", "system"):
                        sec = usage[field + "_us"] / 1e6
                        if abs(sec * os.sysconf("SC_CLK_TCK") - ticks[field + "_ticks"]) > 1.01:
                            raise ValueError(f"client {field} CPU disagrees with procfs in {directory}")
                    row = dict(block=block, slot=slot, client=name, client_codec="prost", server="before",
                               server_codec="prost", **cell, **result, **usage, throttled=delta)
                    verify(smoke["validate_metrics"], out, {k: str(v) for k, v in row.items()}, calls)
                    if writer is None:
                        writer = csv.DictWriter(file, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    file.flush()


if __name__ == "__main__":
    main()
