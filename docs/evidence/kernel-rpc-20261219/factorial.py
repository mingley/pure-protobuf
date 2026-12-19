"""Repeat native loopback changes with only one endpoint changing at a time."""
import argparse
import csv
from pathlib import Path
import random
from runpy import run_path
from types import SimpleNamespace

WORK = [
    ("unary", 1, 32768),
    ("server_stream", 128, 4096),
    ("client_stream", 8, 32768),
    ("client_stream", 128, 4096),
    ("bidi", 8, 8192),
    ("bidi_pipelined", 128, 4096),
]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    peers = {"before": args.before.resolve(strict=True), "native": args.current.resolve(strict=True)}
    pairs = [(client, server) for client in peers for server in peers]
    smoke = run_path("scripts/grpc-load-smoke.py")
    measure = run_path("bench/rpc.py")["measure"]
    verify = run_path("bench/tables.py")["verify_rpc"]
    output = args.output / "samples.csv"
    with output.open("x", newline="") as file:
        writer = None
        for block in range(8):
            # Every pairing visits each position with each CPU assignment.
            # Each pairing also follows every other once per assignment.
            sc, cc = args.cpus if block % 2 == 0 else reversed(args.cpus)
            for shape, count, calls in random.Random(73 + block).sample(WORK, len(WORK)):
                options = SimpleNamespace(calls=calls, allocations=False, copy_client=None)
                cell = dict(shape=shape, stream_messages=count, payload_bytes=1024, in_flight=8,
                            connections=1, workers=2, tls=False, compression="identity", noise=False,
                            warmup_rpcs=64, direct_replies=False, first_response=False, repeat=block,
                            server_cpus=sc, client_cpus=cc)
                for offset in [0, 1, 3, 2]:
                    client, server = pairs[(block // 2 + offset) % 4]
                    directory = args.output / f"{block}-{shape}-{count}-{client}-{server}"
                    directory.mkdir()
                    result = measure(smoke["run_cell"], options, directory, peers[client],
                                     peers[server], dict(cell, pair=("native", "prost") * 2))
                    row = dict(client=client, client_codec="prost", server=server,
                               server_codec="prost", **cell, **result)
                    verify(smoke["validate_metrics"], output, {k: str(v) for k, v in row.items()}, calls)
                    if writer is None:
                        writer = csv.DictWriter(file, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    file.flush()


if __name__ == "__main__":
    main()
