#!/usr/bin/env python3
"""Stress pbrs-grpc against other gRPC implementations, both ways.

The interop cases make one small call at a time. This runs sizes up to and
over the limit, many calls, long and stalled streams, cancellation, deadlines,
connection ages and drains, and fails on a wrong result, a hang, or a
connection that closes when it should not. A relay between the peers counts
connections and prints each GOAWAY.

    python3 scripts/grpc-peer-stress.py --build [--quick] [--only TEXT]

Needs Go for the peer `go` and Python's grpcio for `core`. See
tests/interop/README.md.
"""

import argparse
import os
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BOUNDED = "sizes,over_limit,many_unary,many_large,many_streams"
STREAMS = "long_download,long_upload,long_duplex,bulk_download,bulk_upload,bulk_duplex"
READERS = "slow_reader,stalled_reader,slow_tail"
ENDINGS = "cancel,deadline,early_status,metadata"
ALL = ",".join([BOUNDED, STREAMS, READERS, ENDINGS])
# What --quick leaves out.
SLOW_CASES = ["long_download", "long_upload", "long_duplex", "slow_reader"]
SLOW_RUNS = ["tls", "adaptive-tls", "latency", "ping", "ping-adaptive", "age-streams", "drain-tls"]

# (name, client mode, server mode, relay mode, cases, whether to expect redials)
RUNS = [
    ("plain", "", "", "", ALL, False),
    ("tls", "tls", "tls", "", ALL, False),
    ("adaptive", "adaptive", "adaptive", "", ALL + ",idle", False),
    ("adaptive-tls", "adaptive,tls", "adaptive,tls", "", ALL, False),
    ("latency", "", "", "delay=10", STREAMS + "," + READERS, False),
    ("adaptive-latency", "adaptive", "adaptive", "delay=10", STREAMS + "," + READERS, False),
    ("streams", "", "streams=10", "", BOUNDED + ",cancel,deadline", False),
    ("gzip", "gzip", "gzip", "", ALL, False),
    ("ping", "ping=300", "ping=300,permit=100", "", BOUNDED + "," + READERS + ",idle", False),
    ("ping-adaptive", "ping=300,adaptive", "ping=300,permit=100,adaptive", "", "sizes,idle", False),
    ("age", "", "age=150", "", "steady", True),
    ("age-tls", "tls", "age=150,tls", "", "steady", True),
    ("age-streams", "", "age=150,streams=5", "", "steady", True),
    ("drain", "", "", "", "drain", False),
    ("drain-tls", "tls", "tls", "", "drain", False),
]


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def wait_for(port, process):
    until = time.monotonic() + 20
    while time.monotonic() < until and process.poll() is None:
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", port)) == 0:
                return
        time.sleep(0.05)
    raise RuntimeError("a peer did not start")


def build(args):
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "pbrs-grpc", "--example", "peer_stress"],
        cwd=ROOT,
        check=True,
    )
    if "go" in args.peers:
        subprocess.run(
            ["go", "build", "-mod=readonly", "-o", str(args.go.resolve()), "./stress"],
            cwd=ROOT / "tests/interop/go",
            check=True,
        )


class Peers:
    def __init__(self, args):
        self.native = [str(args.native)]
        self.commands = {
            "pbrs": self.native,
            "go": [str(args.go)],
            "core": [args.python, str(ROOT / "scripts/grpc_core_stress.py")],
        }
        for extra in args.extra:
            name, _, command = extra.partition("=")
            self.commands[name] = command.split()
        self.env = dict(os.environ, PEER_STRESS_TLS_DATA=str(ROOT / "pbrs-grpc/tests/tls_data"))

    def run(self, client, server, run, cases, scale, limit):
        _, client_mode, server_mode, relay_mode, _, redials = run
        logs = tempfile.TemporaryDirectory(prefix="peer-stress-")
        started, port, front = [], free_port(), free_port()

        def start(name, command):
            log = open(Path(logs.name) / name, "w+")
            process = subprocess.Popen(command, stdout=log, stderr=log, env=self.env)
            started.append(process)
            return process, log

        try:
            serve, serve_log = start(
                "server", [*self.commands[server], "serve", str(port), server_mode]
            )
            wait_for(port, serve)
            tls = ",tls" if "tls" in client_mode else ""
            relay, relay_log = start(
                "relay", [*self.native, "relay", str(front), str(port), relay_mode + tls]
            )
            # Checked without a connection, which would count.
            time.sleep(0.2)
            call, call_log = start(
                "client",
                [
                    *self.commands[client],
                    "call",
                    str(front),
                    f"{client_mode},scale={scale},limit={limit}",
                    cases,
                ],
            )
            until = time.monotonic() + limit * (cases.count(",") + 1) + 30
            stopped = False
            while call.poll() is None and time.monotonic() < until:
                if not stopped and "drain" in cases and "READY" in self.read(call_log):
                    serve.send_signal(signal.SIGTERM)
                    stopped = True
                time.sleep(0.05)
            hung = call.poll() is None
            time.sleep(0.1)
            output, wire = self.read(call_log), self.read(relay_log)
            connections = wire.count("connection ")
            problems = [line for line in output.splitlines() if line.startswith("FAIL")]
            if hung:
                problems.append("the client hangs")
            elif call.returncode and not problems:
                problems.append(f"the client exits with {call.returncode}: {output[-2000:]}")
            if serve.poll() is not None and not stopped:
                problems.append(f"the server exits: {self.read(serve_log)[-2000:]}")
            if connections != 1 and not redials:
                problems.append(f"{connections} connections, want 1")
            if redials and connections < 3:
                problems.append(f"{connections} connections, want several")
            closes = [line for line in wire.splitlines() if "GOAWAY" in line]
            errors = [line for line in closes if "code=0" not in line]
            if errors and not problems:
                problems.append("a GOAWAY with an error")
            if problems:
                problems += closes[:8] + self.read(serve_log).splitlines()[-5:]
            return output, problems
        finally:
            for process in reversed(started):
                if process.poll() is None:
                    process.kill()
                process.wait()
            logs.cleanup()

    @staticmethod
    def read(log):
        return Path(log.name).read_text(errors="replace")


def directions(peer):
    """`peer` both ways, or one way as `client:server`."""
    if ":" in peer:
        return [tuple(peer.split(":"))]
    return list(dict.fromkeys([(peer, "pbrs"), ("pbrs", peer)]))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("--native", type=Path, default=target / "release/examples/peer_stress")
    parser.add_argument("--go", type=Path, default=target / "interop-go/stress")
    parser.add_argument("--python", default=sys.executable, help="a Python with grpcio")
    parser.add_argument("--peers", default="go,core")
    parser.add_argument("--extra", action="append", default=[], metavar="NAME=COMMAND")
    parser.add_argument("--build", action="store_true", help="build the peers first")
    parser.add_argument("--quick", action="store_true", help="only a part of the runs")
    parser.add_argument("--only", default="", help="runs whose name contains this")
    parser.add_argument("--cases", help="instead of the cases of each run")
    parser.add_argument("--scale", type=int, default=1)
    parser.add_argument("--limit", type=int, default=60, help="seconds per case")
    parser.add_argument("-v", "--verbose", action="store_true")
    args = parser.parse_args()
    if args.build:
        build(args)
    peers = Peers(args)
    failed = total = 0
    for peer in args.peers.split(","):
        for client, server in directions(peer):
            for run in RUNS:
                name = f"{client}->{server} {run[0]}"
                if args.only not in name or (args.quick and run[0] in SLOW_RUNS):
                    continue
                # C core refuses streams within its own limit, for any client,
                # because it counts a stream that has ended a little longer.
                if server == "core" and "streams=" in run[2]:
                    continue
                cases = args.cases or run[4]
                if args.quick and not args.cases:
                    cases = ",".join(c for c in cases.split(",") if c not in SLOW_CASES)
                start = time.monotonic()
                output, problems = peers.run(client, server, run, cases, args.scale, args.limit)
                total += 1
                failed += bool(problems)
                verdict = "FAIL" if problems else "ok"
                print(f"{verdict} {name} {time.monotonic() - start:.1f} s", flush=True)
                if args.verbose:
                    print("    " + output.strip().replace("\n", "\n    "), flush=True)
                for problem in problems:
                    print(f"    {problem[:600]}", flush=True)
    print(f"{failed} of {total} runs failed")
    sys.exit(1 if failed or not total else 0)


if __name__ == "__main__":
    main()
