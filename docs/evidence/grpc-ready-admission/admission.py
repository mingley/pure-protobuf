"""Pair a bounded ready-task trace with an untraced run of the same binary."""
import argparse
import gzip
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-driver-wakes"))
import windows
from windows import wakes

digest = wakes.sweep.measure.digest
LIMIT = 4096
HOOK = "PBRS_READY_TRACE"


def sources():
    paths = (Path(__file__), HERE / "ready.patch")
    return {**windows.sources(), **{p.name: digest(p) for p in paths}}


def jobs():
    for i, job in enumerate(windows.jobs()):
        # Each setting sees each order twice. Balance within each block too.
        arms = ("plain", "trace")
        for arm in (arms if i % 2 == 0 else reversed(arms)):
            yield {**job, "arm": arm}


def run(binary, job):
    env = dict(os.environ, TOKIO_WORKER_THREADS=str(wakes.WORKERS))
    if job["arm"] == "trace":
        env[HOOK] = str(min(LIMIT, job["count"]))
    cmd = ["taskset", "-c", job["cpus"], binary, *job["control"]]
    before = wakes.snapshot()
    result = subprocess.run(cmd, capture_output=True, text=True, timeout=22, env=env)
    done = wakes.snapshot()
    return dict(job=job, before=before, client_done=done, exit=result.returncode,
                stderr=result.stderr.strip(), metrics=json.loads(result.stdout))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    if args.out.exists() or os.getenv("LD_PRELOAD") or HOOK in os.environ or 1 not in os.sched_getaffinity(0):
        parser.error("use a new path on Linux with CPU 1 and no preload or ready trace hooks")
    binary = args.binary.resolve()
    stats, quota = wakes.sweep.STATS, wakes.sweep.QUOTA
    data = dict(binary=digest(binary), sources=sources(), workers=wakes.WORKERS,
                quota=quota.read_text().strip(), before=stats.read_text(),
                cells=[run(binary, job) for job in jobs()], after=stats.read_text())
    if (data["sources"], data["binary"], data["quota"]) != (sources(), digest(binary), quota.read_text().strip()):
        raise RuntimeError("source, binary or CPU quota changed")
    with args.out.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))
