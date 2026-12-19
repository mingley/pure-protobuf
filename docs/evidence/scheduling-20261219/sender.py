"""Swap the native client alone against fixed native and Tonic servers."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import random
from runpy import run_path
from types import SimpleNamespace

from pool import cell_for, exclusive

PAIRS = [("before", "native"), ("native", "native"), ("before", "tonic"), ("native", "tonic")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stock", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--lock", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    parser.add_argument("--connections", type=int, choices=[1, 4], default=1)
    args = parser.parse_args()
    clients = {"before": args.stock.resolve(strict=True), "native": args.candidate.resolve(strict=True)}
    assert len({hashlib.sha256(p.read_bytes()).digest() for p in clients.values()}) == 2
    args.output.mkdir(parents=True)
    samples = args.output / "samples.csv"
    smoke = run_path("scripts/grpc-load-smoke.py")
    bench = run_path("bench/rpc.py")
    verify = run_path("bench/tables.py")["verify_rpc"]
    work = [(s, n) for s, sizes in bench["SHAPES"].items() for n in sizes]
    with samples.open("x", newline="") as out:
        for block in range(8):
            for shape, messages in random.Random(625 + block).sample(work, len(work)):
                with exclusive(args.lock):
                    for position, offset in enumerate((0, 1, 3, 2)):
                        client, server = PAIRS[(offset + block // 2) % 4]
                        masks = args.cpus[::-1] if block % 2 else args.cpus
                        cell = cell_for(0, masks, shape, messages, args.connections)
                        cell["repeat"] = block
                        pair = ("native", "prost", server, "prost")
                        folder = args.output / f"{block}-{shape}-{messages}-{client}-{server}"
                        folder.mkdir()
                        calls = bench["volume"](cell)
                        opts = SimpleNamespace(calls=calls, allocations=False, copy_client=None)
                        result = bench["measure"](smoke["run_cell"], opts, folder, clients[client],
                                                  clients["before"], dict(cell, pair=pair))
                        report = json.loads((folder / str(calls) / "run.json").read_text())
                        for role, expected in (("server", "before"), ("client", client)):
                            if report["commands"][role][3] != str(clients[expected]):
                                raise ValueError(f"unexpected {role} executable in {folder}")
                        row = dict(client=client, client_codec="prost", server=server, server_codec="prost",
                                   **cell, **result, **report["client_rusage"], position=position)
                        verify(smoke["validate_metrics"], samples, {k: str(v) for k, v in row.items()}, calls)
                        writer = csv.DictWriter(out, fieldnames=row, lineterminator="\n")
                        if not out.tell():
                            writer.writeheader()
                        writer.writerow(row)
                        out.flush()
                print(block, shape, messages, flush=True)


if __name__ == "__main__":
    main()
