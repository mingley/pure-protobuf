"""Scheduled h2c on loopback, one varied endpoint per run, fixed Tonic/Prost peer."""
import argparse
import fcntl
import gzip
import hashlib
import itertools
import json
import os
from pathlib import Path
import random
import re
import resource
import subprocess
import tempfile

DURATION = 2
ORDERS = list(itertools.permutations(("before", "after", "tonic")))
# Endpoint, shape, serialized protobuf bytes in both directions, RPC/s.
CASES = [(side, "bidi_pipelined", n, 2000)
         for side in ("server", "client") for n in (53, 54, 55)]
CASES += [(side, "bidi", 54, 500) for side in ("server", "client")]


def server_cpu(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def usage():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_stime + r.ru_utime


def run(args, label, case):
    side, shape, n, rate = case
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    sizes = ["--codec", "prost", "--payload-pattern", "noise",
             "--req-bytes", str(n - 8), "--resp-bytes", str(n - 4)]

    def command(endpoint, cpus, action):
        role = label if endpoint == side else "tonic"
        binary = args.after if role == "after" else args.before
        transport = "tonic" if role == "tonic" else "native"
        return ["taskset", "-c", cpus, binary, action, "--transport", transport, *sizes]

    cmd = command("server", args.server_cpus, "load-server") + ["--port", "0"]
    with tempfile.TemporaryDirectory() as directory, subprocess.Popen(
        cmd, env=env, text=True, stdout=subprocess.PIPE
    ) as server:
        try:
            ready = server.stdout.readline().strip()
            if "payload_pattern=noise" not in ready or "codec=prost" not in ready:
                raise RuntimeError(ready)
            addr = re.search(r"addr=(\S+)", ready)[1]
            path = Path(directory) / "result.json"
            cmd = command("client", args.client_cpus, "load") + [
                "--server_addr", addr, "--shape", shape, "--stream-msgs", "32",
                "--connections", "1", "--warmup-rpcs", "3", "--max-in-flight", "64",
                "--distribution", "constant", "--rate", str(rate),
                "--duration-secs", str(DURATION), "--output", path]
            s, c = server_cpu(server.pid), usage()
            proc = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=30)
            client = usage() - c
            server_time = server_cpu(server.pid) - s
            status = Path(f"/proc/{server.pid}/status").read_text()
            peak = int(re.search(r"VmHWM:\s+(\d+) kB", status)[1])
            if server.poll() is not None or not path.exists() or proc.returncode not in (0, 1):
                raise RuntimeError((case, label, proc.returncode, proc.stderr[-800:], proc.stdout[-300:]))
            m = json.loads(path.read_text())
        finally:
            server.terminate()
            server.wait(timeout=10)
    for key in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
        if m.get(key):
            m[key].pop("histogram", None)
            m[key].pop("raw_samples_nanos", None)
    return dict(label=label, status=proc.returncode, client_cpu=client, server_cpu=server_time,
                server_peak_kib=peak, metrics=m)


def identity(args):
    return {k: hashlib.sha256(getattr(args, k).read_bytes()).hexdigest()
            for k in ("before", "after")}


def measure(args):
    hashes = identity(args)
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    args.out.mkdir(parents=True, exist_ok=True)
    for block in range(6):
        cases = CASES.copy()
        random.Random(570 + block).shuffle(cases)
        for case in cases:
            index = CASES.index(case)
            order = ORDERS[(block + index) % len(ORDERS)]
            filename = args.out / f"{block}-{index}.json.gz"
            if filename.exists():
                raise FileExistsError(filename)
            with open(lock, "a") as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                rows = [run(args, label, case) for label in order]
            entry = dict(identity=hashes, block=block, case=case, rows=rows,
                         server_cpus=args.server_cpus, client_cpus=args.client_cpus)
            filename.write_bytes(gzip.compress(json.dumps(entry, separators=(",", ":")).encode(), mtime=0))
            print(block, *case, [(r["label"], r["metrics"]["successful_rpcs"],
                                  r["metrics"]["queue_overflows"], r["status"]) for r in rows],
                  flush=True)
            if args.smoke:
                return
    assert hashes == identity(args)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("before", "after", "out"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--server-cpus", default="0,1")
    parser.add_argument("--client-cpus", default="2,3")
    parser.add_argument("--smoke", action="store_true")
    measure(parser.parse_args())
