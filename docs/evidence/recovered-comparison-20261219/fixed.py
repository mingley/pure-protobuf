"""Repeat long response streams with a fixed client and balanced server order."""
import argparse
import csv
from itertools import permutations
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    smoke = run_path("scripts/grpc-load-smoke.py")
    measure = run_path("bench/rpc.py")["measure"]
    verify = run_path("bench/tables.py")["verify_rpc"]
    options = SimpleNamespace(calls=432, allocations=False, copy_client=None)
    servers = {"before": args.before.resolve(), "native": args.current.resolve(),
               "tonic": args.before.resolve()}
    output = args.output / "samples.csv"
    with output.open("x", newline="") as file:
        writer = None
        for index, order in enumerate(permutations(servers)):
            for flip in (0, 1):
                block = index * 2 + flip
                server, client = ("1,2", "3,4") if flip == 0 else ("3,4", "1,2")
                clients = ("before", "tonic") if (index + flip) % 2 else ("tonic", "before")
                # Both clients use the same baseline executable throughout.
                for name in clients:
                    for peer in order:
                        ct = "native" if name == "before" else name
                        st = "native" if peer == "before" else peer
                        cell = dict(shape="server_stream", stream_messages=64, payload_bytes=131072,
                                    in_flight=4, connections=1, compression="identity", tls=False,
                                    workers=2, noise=False, warmup_rpcs=24, direct_replies=False,
                                    first_response=True, repeat=block, server_cpus=server, client_cpus=client)
                        directory = args.output / f"{block}-server_stream-64-{name}-{peer}"
                        directory.mkdir()
                        result = measure(smoke["run_cell"], options, directory, args.before.resolve(),
                                         servers[peer], dict(cell, pair=(ct, "prost", st, "prost")))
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
