"""Measure two client CPUs with fixed Tonic and a no-network control."""
import argparse
import fcntl
import gzip
import json
import os
from itertools import permutations, product
from pathlib import Path
import random
import resource
from runpy import run_path
from types import SimpleNamespace
import subprocess
from tempfile import TemporaryDirectory

EVIDENCE = Path("docs/evidence/scheduling-20261219")
LOAD = run_path(str(EVIDENCE / "admission-queue/indexed/load.py"))
THROTTLED = run_path("docs/evidence/upload-20261219/cpu/repeat.py")["throttled"]
SECONDS = 2
RATES = (6500, 17000, 25000)
PEERS = ("ready", "native", "tonic")
ARMS = ("default", "one", "pinned")
ORDERS = tuple(permutations(ARMS))


def due(rate):
    # The benchmark advances by a whole number of ns, starting at zero.
    period = round(1e9 / rate)
    return (SECONDS * 10**9 + period - 1) // period


def schedule():
    for block in range(len(ORDERS)):
        cells = list(product(RATES, PEERS))
        random.Random(72237 + block).shuffle(cells)
        for rate, peer in cells:
            offset = (RATES.index(rate) + 2 * PEERS.index(peer) + block) % len(ORDERS)
            yield block, rate, peer, ORDERS[offset]


def run(args, cpus, address, rate, peer, arm):
    worker, driver = cpus.split(",")
    pinned = arm == "pinned"
    env = dict(os.environ, TOKIO_WORKER_THREADS="2" if arm == "default" else "1")
    if pinned:
        env["PBRS_BENCH_DISPATCH_CPU"] = driver
    binary = args.trial if pinned else args.before
    with TemporaryDirectory() as tmp:
        out = Path(tmp) / "metrics.json"
        cmd = ["taskset", "-c", worker if pinned else cpus, binary]
        if peer == "ready":
            cmd += ["load-control", "--rpc-count", str(due(rate))]
        else:
            cmd += ["load", "--transport", peer, "--codec", "prost",
                    "--server_addr", address, "--shape", "server_stream",
                    "--stream-msgs", "2", "--resp-bytes", "64", "--connections", "1",
                    "--warmup-rpcs", "3", "--first-response-latency", "--output", out]
        cmd += ["--distribution", "constant", "--rate", str(rate),
                "--duration-secs", str(SECONDS), "--max-in-flight", "512"]
        prior = THROTTLED()
        start = resource.getrusage(resource.RUSAGE_CHILDREN)
        process = subprocess.run(cmd, capture_output=True, text=True, timeout=30, env=env)
        end = resource.getrusage(resource.RUSAGE_CHILDREN)
        throttles = THROTTLED() - prior
        if process.returncode not in (0, 1) or (peer != "ready" and not out.exists()):
            raise RuntimeError((cmd, process.returncode, process.stdout[-500:], process.stderr[-500:]))
        metrics = json.loads(process.stdout if peer == "ready" else out.read_text())
    for name in ("first_response_latency_nanos", "service_latency_nanos", "e2e_latency_nanos"):
        if dist := metrics.get(name):
            dist["count"] = dist.pop("histogram")["total_count"]
            dist.pop("raw_samples_nanos", None)
    return dict(arm=arm, status=process.returncode, metrics=metrics, client_cpus=cpus,
                user=end.ru_utime - start.ru_utime, system=end.ru_stime - start.ru_stime,
                involuntary=end.ru_nivcsw - start.ru_nivcsw, throttles=throttles)


def capture(args):
    if "PBRS_BENCH_DISPATCH_CPU" in os.environ:
        raise ValueError("unset PBRS_BENCH_DISPATCH_CPU before replay")
    for mask in args.cpus:
        if len(mask.split(",")) != 2:
            raise ValueError("provide two CPUs per endpoint")
    cpus = {int(i) for mask in args.cpus for i in mask.split(",")}
    if len(cpus) != 4 or not cpus <= os.sched_getaffinity(0):
        raise ValueError("provide disjoint, available CPU pairs")
    identity = {key: LOAD["digest"](path) for key, path in
                (("before", args.before), ("trial", args.trial))}
    if identity["before"] == identity["trial"]:
        raise ValueError("identical builds")
    args.out.mkdir()
    (args.out / "builds.json").write_text(json.dumps(identity, indent=2) + "\n")
    lock = os.getenv("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    for block, rate, peer, order in schedule():
        server_cpu, client_cpu = args.cpus[::1 if block % 2 == 0 else -1]
        params = SimpleNamespace(server_cpus=server_cpu, before=args.before)
        with open(lock, "a") as guard:
            fcntl.flock(guard, fcntl.LOCK_EX)
            if peer == "ready":
                rows = [run(args, client_cpu, None, rate, peer, arm) for arm in order]
            else:
                with LOAD["fixed_peer"](params, 10) as addr:
                    rows = [run(args, client_cpu, addr, rate, peer, arm) for arm in order]
        report = dict(block=block, rate=rate, peer=peer, rows=rows, builds=identity,
                      server_cpus=server_cpu)
        path = args.out / f"{block}-{rate}-{peer}.json.gz"
        path.write_bytes(gzip.compress(json.dumps(report).encode(), mtime=0))
        print(block, rate, peer, [(r["arm"], r["status"]) for r in rows], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("trial", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--cpus", nargs=2, default=["0,1", "2,3"])
    capture(parser.parse_args())
