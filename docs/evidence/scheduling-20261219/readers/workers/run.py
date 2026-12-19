"""Compare one and two client workers against a fixed two-worker Tonic server."""
import argparse
import csv
import fcntl
import hashlib
import json
import os
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace

ARMS = [(name, n) for name in ("before", "native", "repeat", "tonic") for n in (1, 2)]
CALLS = 65536
CODECS = ("prost", "pbrs")


def order(block, codec):
    # Williams design. Each ordered pair of distinct arms is adjacent once
    # per placement. A block always includes the duplicate native process.
    offset = block // 2 + 3 * (block % 2) + 4 * CODECS.index(codec)
    return [ARMS[(i + offset) % 8] for i in (0, 1, 7, 2, 6, 3, 5, 4)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["0,1", "2,3"])
    args = parser.parse_args()
    cpus = [set(map(int, group.split(","))) for group in args.cpus]
    if any(len(p) != 2 for p in cpus) or cpus[0] & cpus[1] or not set.union(*cpus) <= os.sched_getaffinity(0):
        parser.error("use two disjoint pairs of available CPUs")
    old, current = args.before.resolve(strict=True), args.current.resolve(strict=True)
    hashes = [hashlib.sha256(path.read_bytes()).hexdigest() for path in (old, current)]
    if hashes[0] == hashes[1]:
        parser.error("expected two distinct builds")
    smoke = run_path("scripts/grpc-load-smoke.py")
    bench = run_path("bench/rpc.py")
    verify = run_path("bench/tables.py")["verify_rpc"]
    throttle = run_path("docs/evidence/upload-20261219/cpu/repeat.py")["throttled"]
    args.output.mkdir(parents=True)
    (args.output / "binaries.sha256").write_text(f"{hashes[0]}  before\n{hashes[1]}  current\n")
    options = SimpleNamespace(calls=CALLS, allocations=False, copy_client=None)
    out = args.output / "samples.csv"
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    with out.open("x", newline="") as file, open(lock, "a") as guard:
        writer = None
        for block in range(16):
            server_mask, client_mask = args.cpus if block % 2 == 0 else reversed(args.cpus)
            for codec in (CODECS if (block // 2) % 2 == 0 else reversed(CODECS)):
                fcntl.flock(guard, fcntl.LOCK_EX)
                for slot, (arm, workers) in enumerate(order(block, codec)):
                    name = "native" if arm == "repeat" else arm
                    binary = old if name == "before" else current
                    wire = "prost" if name == "tonic" else codec
                    repeat = block * 16 + CODECS.index(codec) * 8 + slot
                    cell = dict(shape="client_stream", stream_messages=8, payload_bytes=1024,
                                in_flight=8, connections=1, workers=2, client_workers=workers,
                                compression="identity", tls=False, noise=False, warmup_rpcs=64,
                                first_response=False, direct_replies=False, repeat=repeat,
                                server_cpus=server_mask, client_cpus=client_mask)
                    directory = args.output / f"{repeat}-client_stream-8-{name}-tonic"
                    directory.mkdir()
                    pair = ("tonic" if name == "tonic" else "native", wire, "tonic", "prost")
                    start = throttle()
                    result = bench["measure"](smoke["run_cell"], options, directory, binary, current,
                                              dict(cell, pair=pair))
                    delta = throttle() - start
                    report = json.loads((directory / str(CALLS) / "run.json").read_text())
                    for side, path in (("client", binary), ("server", current)):
                        if report["commands"][side][3] != str(path):
                            raise ValueError(f"wrong {side} in {directory}")
                    row = dict(block=block, slot=slot, codec=codec, arm=arm, client=name,
                               client_codec=wire, server="tonic", server_codec="prost", **cell,
                               **result, **report["client_rusage"], throttled=delta)
                    verify(smoke["validate_metrics"], out, {k: str(v) for k, v in row.items()}, CALLS)
                    if writer is None:
                        writer = csv.DictWriter(file, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    file.flush()
                fcntl.flock(guard, fcntl.LOCK_UN)
                print(block, codec, flush=True)


if __name__ == "__main__":
    main()
