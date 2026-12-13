"""Compare two load drivers, always using the unmodified binary for the peer."""

import argparse
import gzip
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-generator-control"))
import measure

ARMS = ("base", "candidate")
QUOTA = Path("/sys/fs/cgroup/cpu.max")
STATS = QUOTA.with_name("cpu.stat")


def sources():
    files = (HERE / "driver.patch", Path(__file__), Path(measure.__file__),
             Path(measure.cases.__file__), Path(measure.cases.capture.__file__))
    return {p.name: measure.digest(p) for p in files}


def binaries(directory):
    return {arm: measure.digest(directory / arm) for arm in ARMS}


def jobs():
    # The second block reverses rates, endpoint order and arm order.
    template = list(measure.jobs())
    for block, rates in [(1, (2000, 8000)), (2, (8000, 2000))]:
        pairs = [j for j in template if j["block"] == block and "client" in j]
        control = next(j for j in template if j["block"] == block and j.get("cpus") == "1")
        pairs.insert(0 if block == 1 else len(pairs), control)
        for rate in rates:
            for j in pairs:
                key = "control" if "control" in j else "client"
                args = [f"--rate={rate}" if s.startswith("--rate=") else s for s in j[key]]
                for arm in (ARMS if block == 1 else ARMS[::-1]):
                    yield {**j, key: args, "arm": arm, "count": 4096, "rate": rate}

    # Force permit exhaustion on the same slow Tonic peer with both clients.
    for j in measure.cases.jobs():
        if j["gap_ms"]:
            args = [s for s in j["client"] if not s.startswith("--trace-offers=")]
            for arm in (ARMS if j["role"] == "tonic" else ARMS[::-1]):
                yield {**j, "client": args, "arm": arm}


def run(directory, job):
    binary = directory / job["arm"]
    if "control" in job:
        return measure.run(binary, job)

    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "metrics.json"
        peer = subprocess.Popen(["taskset", "-c", "4", directory / "base", *job["server"]],
                                env=env, stdout=subprocess.PIPE, text=True)
        try:
            line = peer.stdout.readline().strip()
            if not line.startswith("READY "):
                raise RuntimeError(f"server did not start: {line}")
            ready = dict(field.split("=", 1) for field in line.split()[1:])
            # RUSAGE_CHILDREN only includes children we have waited for. Reap
            # the client (all threads, including pacing) before the server.
            before = measure.child_cpu()
            result = subprocess.run(
                ["taskset", "-c", "1", binary, *job["client"],
                 "--server_addr=" + ready["addr"], "--output=" + str(path)],
                env=env, capture_output=True, text=True, timeout=22)
            after = measure.child_cpu()
            if not path.exists() or peer.poll() is not None:
                raise RuntimeError(result.stderr or "peer exited early")
        finally:
            peer.terminate()
            peer.wait(timeout=3)
            peer.stdout.close()
        return dict(job=job, ready=ready, exit=result.returncode, stderr=result.stderr.strip(),
                    process_cpu_seconds=after - before, peer_cpu_seconds=measure.child_cpu() - after,
                    metrics=json.loads(path.read_bytes()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="directory with base and candidate executables")
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    if args.out.exists() or os.getenv("LD_PRELOAD") or not {1, 4} <= os.sched_getaffinity(0):
        parser.error("use a new path on Linux with CPUs 1 and 4 and no preload hooks")
    directory = args.directory.resolve()
    builds = binaries(directory)
    if builds["base"] == builds["candidate"]:
        parser.error("the two binaries must differ")
    data = dict(binaries=builds, sources=sources(), quota=QUOTA.read_text().strip(),
                before=STATS.read_text(), cells=[])
    for job in jobs():
        row = run(directory, job)
        data["cells"].append(row)
        print(job["block"], job["rate"], job.get("role", "control"), job.get("peer", "-"),
              job["arm"], row["exit"], row["metrics"]["scheduling_lag_nanos"]["p50"], flush=True)
    data["after"] = STATS.read_text()
    if builds != binaries(directory) or data["sources"] != sources():
        raise RuntimeError("experiment changed during the sweep")
    with args.out.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
