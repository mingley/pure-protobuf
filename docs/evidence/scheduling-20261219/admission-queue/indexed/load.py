"""Test client admission against a fixed Tonic server on reserved Linux CPUs."""
import argparse
from contextlib import contextmanager
import fcntl
import gzip
import hashlib
from itertools import permutations
import json
import os
from pathlib import Path
import random
import re
import resource
import subprocess
import tempfile
import time

# Name, concurrent calls or in-flight cap, gap (ms), constant offers/s.
CASES = [
    ("below", 128, 10, 0), ("double", 512, 10, 0),
    ("quad", 1024, 10, 0), ("no-gap", 512, 0, 0),
    ("light", 512, 10, 6500),
    ("scheduled", 512, 10, 17000), ("overload", 512, 10, 25000),
]
PEERS = ("before", "indexed", "tonic")
ORDERS = list(permutations(PEERS))
ENV = dict(os.environ, TOKIO_WORKER_THREADS="2")
DURATION = 2


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


@contextmanager
def fixed_peer(args, gap):
    cmd = ["taskset", "-c", args.server_cpus, args.before, "load-server",
           "--transport", "tonic", "--codec", "prost", "--port", "0",
           "--reply-gap-ms", str(gap), "--req-bytes", "0", "--resp-bytes", "64"]
    with subprocess.Popen(cmd, env=ENV, text=True, stdout=subprocess.PIPE) as server:
        try:
            ready = server.stdout.readline().strip()
            assert "transport=tonic codec=prost" in ready, ready
            if gap:
                assert f"reply_gap_ms={gap}" in ready, ready
            yield re.search(r"addr=(\S+)", ready)[1]
            assert server.poll() is None
        finally:
            server.terminate()
            server.wait(timeout=10)


def run_client(args, label, addr, case, trace=False):
    name, cap, _, rate = case
    binary = args.indexed if label == "indexed" else args.before
    transport = "tonic" if label == "tonic" else "native"
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "load.json"
        cmd = ["taskset", "-c", args.client_cpus, binary, "load",
               "--transport", transport, "--codec", "prost", "--server_addr", addr,
               "--shape", "server_stream", "--stream-msgs", "2", "--resp-bytes", "64",
               "--connections", "1", "--warmup-rpcs", "3", "--max-in-flight", str(cap),
               "--distribution", "constant" if rate else "closed",
               "--duration-secs", str(DURATION), "--output", path, "--first-response-latency"]
        if rate:
            cmd.extend(["--rate", str(rate)])
        if trace:
            cmd.extend(["--trace-offers", "32", "--trace-overflow"])
        start = cpu()
        proc = subprocess.run(cmd, text=True, capture_output=True, timeout=30, env=ENV)
        used = cpu() - start
        if not path.exists():
            raise RuntimeError((name, label, proc.returncode, proc.stderr[-500:], proc.stdout[-500:]))
        m = json.loads(path.read_text())
    # Keep exact counts and distributions. Omit only histogram bins and raw per-call vectors.
    for key in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
        if m.get(key):
            m[key].pop("histogram", None)
            m[key].pop("raw_samples_nanos", None)
    return dict(label=label, client_cpu=used, status=proc.returncode, metrics=m)


def measure(args):
    identity = {name:digest(getattr(args, name)) for name in PEERS[:2]}
    identity.update(client_cpus=args.client_cpus, server_cpus=args.server_cpus)
    args.directory.mkdir(parents=True, exist_ok=True)
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    for block in range(len(ORDERS)):
        cases = CASES.copy()
        random.Random(3371 + block).shuffle(cases)
        for case in cases:
            filename = args.directory / f"{block}-{case[0]}.json.gz"
            if filename.exists():
                raise FileExistsError(filename)
            order = ORDERS[(block + CASES.index(case)) % len(ORDERS)]
            with open(lock, "a") as handle:
                fcntl.flock(handle, fcntl.LOCK_EX)
                with fixed_peer(args, case[2]) as addr:
                    rows = [run_client(args, label, addr, case) for label in order]
            record = dict(identity=identity, block=block, case=case, rows=rows)
            with gzip.open(filename, "xt") as out:
                json.dump(record, out, separators=(",", ":"))
            print(time.strftime("%H:%M:%S", time.gmtime()), block, case[0],
                  [(r["label"], r["metrics"]["successful_rpcs"], r["metrics"]["queue_overflows"],
                    r["status"]) for r in rows], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("indexed", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--server-cpus", default="0,1")
    parser.add_argument("--client-cpus", default="2,3")
    measure(parser.parse_args())
