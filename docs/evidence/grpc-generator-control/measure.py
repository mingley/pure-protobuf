"""Bracket the untraced four-reply workload with ready-task controls."""

import argparse
import gzip
import json
import os
from pathlib import Path
import resource
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-offer-completion"))
import cases
from capture import capture, digest


def jobs():
    # Preserve the same offer sequence and both orders. No per-offer tracing.
    for block in (1, 2):
        runs = [j for j in cases.jobs() if j["block"] == block]
        for j in runs:
            j["client"] = [s for s in j["client"] if not s.startswith("--trace-offers=")]
        schedule = [s for s in runs[0]["client"] if s.startswith(
            ("--rate=", "--distribution=", "--max-in-flight=", "--rpc-count=", "--duration-secs="))]
        masks = ["1", "1,2"] if block == 1 else ["1,2", "1"]
        for mask in masks:
            yield dict(block=block, cpus=mask, control=["load-control", *schedule])
        yield from runs
        for mask in reversed(masks):
            yield dict(block=block, cpus=mask, control=["load-control", *schedule])


def child_cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def run(binary, job):
    if "control" not in job:
        return capture(binary, job)
    before = child_cpu()
    result = subprocess.run(["taskset", "-c", job["cpus"], binary, *job["control"]],
                            env=dict(os.environ, TOKIO_WORKER_THREADS="2"),
                            capture_output=True, text=True, timeout=22)
    cpu = child_cpu() - before
    if not result.stdout:
        raise RuntimeError(result.stderr)
    return dict(job=job, exit=result.returncode, stderr=result.stderr.strip(),
                process_cpu_seconds=cpu, metrics=json.loads(result.stdout))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("out", type=Path)
    args = p.parse_args()
    if args.out.exists() or os.getenv("LD_PRELOAD") or not {1, 2, 4} <= os.sched_getaffinity(0):
        p.error("choose a new path and use CPUs 1, 2 and 4 with no preload hooks")
    binary = args.binary.resolve()
    data = dict(binary=digest(binary), driver=digest(Path(__file__)),
                template=digest(Path(cases.__file__)), original=digest(cases.HERE.parent /
                    "grpc-offer-trace-20261211" / "capture.py"),
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(), cells=[])
    for job in jobs():
        cell = run(binary, job)
        if data["binary"] != digest(binary):
            raise RuntimeError("binary changed")
        data["cells"].append(cell)
        print(job["block"], job.get("cpus", job.get("role")), job.get("peer", "control"),
              cell["exit"], cell["metrics"]["scheduling_lag_nanos"]["p50"], flush=True)
    with args.out.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
