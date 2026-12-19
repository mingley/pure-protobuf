"""Report saturated loopback runs separately from successful timings."""
import argparse
import csv
import json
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
    run = run_path("scripts/grpc-load-smoke.py")["run_cell"]
    fields = ("offered_rpcs", "dispatched_rpcs", "completed_rpcs", "successful_rpcs",
              "unstarted_rpcs", "queue_overflows", "unfinished_rpcs", "failed_rpcs", "timeouts")
    with (args.output / "load.csv").open("x", newline="") as file:
        rows = csv.writer(file, lineterminator="\n")
        rows.writerow(["rate", "block", "server", "server_cpus", "client_cpus", *fields,
                       "duration_nanos", "first_unoffered_ns", "passed"])
        # Every position sees both CPU assignments for each server.
        for block, order in enumerate(permutations(("before", "native", "tonic"))):
            even = sum(a > b for i, a in enumerate(order) for b in order[i+1:]) % 2 == 0
            server, client = ("1,2", "3,4") if even else ("3,4", "1,2")
            for rate in (32768, 65536, 98304):
                options = SimpleNamespace(binary=args.before.resolve(), rpc_count=rate,
                                          duration=60, allocation_counts=False)
                for name in order:
                    transport = "native" if name == "before" else name
                    cell = dict(pair=("native", "prost", transport, "prost"),
                                shape="server_stream", payload_bytes=1024, stream_messages=4,
                                in_flight=128, connections=1, workers=2, tls=False,
                                compression="identity", warmup_rpcs=32, rate=rate,
                                repeat=block, server_cpus=server, client_cpus=client)
                    binary = args.before if name == "before" else args.current
                    path = args.output / f"{block}-{rate}-{name}"
                    report = run(options, cell, path, server_binary=binary.resolve())
                    m = json.loads((path / "metrics.json").read_text())
                    if (report.get("server_exit_before_teardown") is not None
                            or m.get("warmup_successful_rpcs") != 32
                            or m["offered_rpcs"] != m["dispatched_rpcs"] + m["unstarted_rpcs"]
                            or m["dispatched_rpcs"] != m["completed_rpcs"] + m["unfinished_rpcs"]
                            or m["completed_rpcs"] != m["successful_rpcs"] + m["failed_rpcs"]):
                        raise ValueError(f"inconsistent accounting in {path}")
                    rows.writerow([rate, block, name, server, client, *(m[f] for f in fields),
                                   m["duration_nanos"], m.get("first_unoffered_ns"), report["passed"]])
                    file.flush()


if __name__ == "__main__":
    main()
