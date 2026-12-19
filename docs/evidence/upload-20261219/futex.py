"""Isolate the syscall counts of native RPC pairs under Linux strace."""
import argparse
import csv
from pathlib import Path
from runpy import run_path
import shutil
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    args = parser.parse_args()
    trace = shutil.which("strace")
    if not trace:
        parser.error("strace is required")
    args.output.mkdir(parents=True)
    run = run_path("scripts/grpc-load-smoke.py")["run_cell"]
    with (args.output / "traced.csv").open("x", newline="") as file:
        out = csv.writer(file, lineterminator="\n")
        out.writerow(["block", "shape", "count", "calls", "role", "server_cpus", "client_cpus",
                      "endpoint", "futex", "futex_errors", "all_syscalls"])
        for block in range(4):
            sc, cc = args.cpus if block % 2 == 0 else reversed(args.cpus)
            for shape, count in [("client_stream", 8), ("server_stream", 4), ("bidi", 8)]:
                cell = dict(shape=shape, stream_messages=count, payload_bytes=1024, in_flight=8,
                            connections=1, workers=2, tls=False, compression="identity", noise=False,
                            warmup_rpcs=0, direct_replies=False, first_response=False, repeat=block,
                            server_cpus=sc, client_cpus=cc, pair=("native", "prost") * 2)
                for role in (["before", "current"] if block < 2 else ["current", "before"]):
                    options = SimpleNamespace(binary=getattr(args, role).resolve(strict=True),
                                              rpc_count=2048, duration=60, strace=trace)
                    directory = args.output / f"{block}-{shape}-{role}"
                    report = run(options, cell, directory, server_binary=options.binary)
                    if not report["passed"]:
                        raise RuntimeError(f"{directory} {report.get('error')}")
                    for side, result in report["syscall_totals"].items():
                        row = result["syscall_counts"].get("futex", dict(calls=0, errors=0))
                        out.writerow([block, shape, count, options.rpc_count, role, sc, cc, side,
                                      row["calls"], row["errors"], result["calls"]])
                    file.flush()


if __name__ == "__main__":
    main()
