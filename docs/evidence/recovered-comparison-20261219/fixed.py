"""Repeat long streams with one fixed endpoint and balanced order."""
import argparse
import csv
from itertools import permutations, product
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--uploads", action="store_true", help="compare clients against a fixed Tonic server")
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    smoke = run_path("scripts/grpc-load-smoke.py")
    measure = run_path("bench/rpc.py")["measure"]
    verify = run_path("bench/tables.py")["verify_rpc"]
    options = SimpleNamespace(calls=16384 if args.uploads else 432, allocations=False, copy_client=None)
    binaries = {"before": args.before.resolve(), "native": args.current.resolve(),
               "tonic": args.before.resolve()}
    output = args.output / "samples.csv"
    with output.open("x", newline="") as file:
        writer = None
        for index, order in enumerate(permutations(binaries)):
            for flip in (0, 1):
                block = index * 2 + flip
                server, client = ("1,2", "3,4") if flip == 0 else ("3,4", "1,2")
                clients = ("before", "tonic") if (index + flip) % 2 else ("tonic", "before")
                pairs = product(order, ["tonic"]) if args.uploads else product(clients, order)
                for name, peer in pairs:
                    ct = "native" if name == "before" else name
                    st = "native" if peer == "before" else peer
                    shape, count, size, flight, warm = (
                        ("client_stream", 128, 1024, 8, 64) if args.uploads
                        else ("server_stream", 64, 131072, 4, 24)
                    )
                    cell = dict(shape=shape, stream_messages=count, payload_bytes=size,
                                in_flight=flight, connections=1, compression="identity", tls=False,
                                workers=2, noise=False, warmup_rpcs=warm, direct_replies=False,
                                first_response=not args.uploads, repeat=block, server_cpus=server, client_cpus=client)
                    directory = args.output / f"{block}-{shape}-{count}-{name}-{peer}"
                    directory.mkdir()
                    result = measure(smoke["run_cell"], options, directory, binaries[name],
                                     binaries[peer], dict(cell, pair=(ct, "prost", st, "prost")))
                    row = dict(client=name, client_codec="prost", server=peer, server_codec="prost",
                               **cell, **result)
                    verify(smoke["validate_metrics"], output, {k: str(v) for k, v in row.items()}, options.calls)
                    if writer is None:
                        writer = csv.DictWriter(file, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    file.flush()


if __name__ == "__main__":
    main()
