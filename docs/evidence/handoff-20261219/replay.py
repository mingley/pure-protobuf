"""Replay the send-room diagnostic with an instrumented rpc-bench on Linux."""
import argparse
import csv
import os
import re
from pathlib import Path
from runpy import run_path
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path, help="new directory for server and client logs")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[3]
    run_cell = run_path(str(root / "scripts/grpc-load-smoke.py"))["run_cell"]
    options = SimpleNamespace(binary=args.binary.resolve(strict=True), rpc_count=36,
                              duration=60, allocation_counts=False)
    args.output.mkdir(parents=True)
    with (args.output / "copies.csv").open("w", newline="") as file:
        rows = csv.writer(file)
        rows.writerow(["messages", "payload_bytes", "in_flight", "mode", "calls",
                       "carry_bytes", "carry_calls"])
        for messages, size, flight in [(128, 4096, 8), (128, 65536, 2), (64, 131072, 4)]:
            cell = dict(pair=["native", "prost"] * 2, shape="server_stream",
                        stream_messages=messages, payload_bytes=size, connections=1,
                        in_flight=flight, tls=False, compression="identity",
                        first_response=True, workers=2, repeat=0)
            for mode in ("off", "frame", "half", "drain"):
                os.environ["PBRS_ROOM"] = mode
                path = args.output / f"{size}-{mode}"
                report = run_cell(options, cell, path)
                if not report["passed"]:
                    raise RuntimeError(f"{path}: {report.get('error')}")
                calls = report["metrics"]["successful_rpcs"]
                if calls != options.rpc_count:
                    raise RuntimeError(f"{path}: only {calls} calls completed")
                stderr = (path / "client.stderr").read_text()
                counts = re.search(r"^carry_bytes=(\d+) carry_calls=(\d+)$", stderr, re.M)
                if counts is None:
                    raise RuntimeError("apply send-room.patch and build with --features copy-counts")
                rows.writerow([messages, size, flight, mode, calls, *counts.groups()])
                print(f"{path.name}: {counts[1]} bytes in {counts[2]} copies", flush=True)


if __name__ == "__main__":
    main()
