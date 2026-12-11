"""Compare two constant-rate pacers. The server is always the original Tonic peer."""

import argparse
import gzip
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-offer-trace-20261211"))
from capture import digest, jobs

PHASES = ("timing", "cpu", "trace")


def schedule(phase):
    for job in jobs():
        if phase != "trace" and job["gap_ms"]:
            continue
        # Keep role and rate reversal from SB-27c. Also reverse pacer order
        # within each matching client/rate pair in the second block.
        swap = (job["block"] == 2) ^ (job["role"] == "tonic") ^ (job["rate"] == 32000)
        for arm in (("thread", "stock") if swap else ("stock", "thread")):
            args = [s for s in job["client"] if phase == "trace" or not s.startswith("--trace-offers=")]
            if arm == "thread":
                args.append("--pacing=thread")
            yield dict(job, phase=phase, arm=arm, client=args)


def cpu_stat():
    return dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())


def run(job, binaries, hook, root):
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server = subprocess.Popen(["taskset", "-c", "4", binaries["stock"], *job["server"]],
                              env=env, stdout=subprocess.PIPE, text=True)
    try:
        line = server.stdout.readline().strip()
        if not line.startswith("READY "):
            raise RuntimeError(line)
        ready = dict(s.split("=", 1) for s in line.split()[1:])
        window = root / "cpu"
        if job["phase"] == "cpu":
            env.update(LD_PRELOAD=str(hook), RPC_WINDOW_FILE=str(window), RPC_WINDOW_WARMUP="32",
                       RPC_WINDOW_SERVER_PID=str(server.pid), RPC_WINDOW_PORT=ready["port"],
                       RPC_WINDOW_OFFERED=str(job["count"]))
        report = root / "report"
        before = cpu_stat()
        result = subprocess.run(
            ["taskset", "-c", "1", binaries[job["arm"]], *job["client"],
             "--server_addr=" + ready["addr"], "--output=" + str(report)],
            env=env, capture_output=True, text=True, timeout=22)
        after = cpu_stat()
        if not report.exists():
            raise RuntimeError(result.stderr)
        row = dict(job=job, ready=ready, exit=result.returncode, stderr=result.stderr.strip(),
                   metrics=json.loads(report.read_bytes()), hook=Path(env.get("LD_PRELOAD", "")).name,
                   throttles=int(after["nr_throttled"]) - int(before["nr_throttled"]))
        if job["phase"] == "cpu":
            lines = [list(map(int, line.split())) for line in window.read_text().splitlines()]
            row.update(sockets=lines[0][0], terminal=lines[0][1], marks=lines[1:])
        return row
    finally:
        server.terminate()
        server.wait(timeout=3)


def pins(directory):
    files = {k: directory / k for k in ("stock", "thread", "wire_cpu.so")}
    files.update(driver=HERE / "sweep.py", patch=HERE / "candidate.patch")
    return {k: digest(v) for k, v in files.items()}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bin-dir", type=Path, required=True, help="stock, thread and wire_cpu.so")
    p.add_argument("--out", type=Path, required=True, help="new directory for the three captures")
    args = p.parse_args()
    if any(k == "LD_PRELOAD" or k.startswith("RPC_WINDOW_") for k in os.environ):
        p.error("use an uninstrumented shell")
    if not {1, 4} <= os.sched_getaffinity(0):
        p.error("schedule requires CPUs 1 and 4")
    args.out.mkdir()
    directory = args.bin_dir.resolve()
    hashes = pins(directory)
    binaries = {k: directory / k for k in ("stock", "thread")}
    for phase in PHASES:
        doc = dict(phase=phase, pins=hashes, quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
                   allowed=sorted(os.sched_getaffinity(0)), cells=[])
        for job in schedule(phase):
            with tempfile.TemporaryDirectory() as tmp:
                row = run(job, binaries, directory / "wire_cpu.so", Path(tmp))
            doc["cells"].append(row)
            print(phase, *(job[k] for k in ("block", "role", "rate", "gap_ms", "arm")),
                  row["metrics"]["queue_overflows"], flush=True)
        if hashes != pins(directory):
            raise RuntimeError("inputs changed during the run")
        raw = json.dumps(doc, separators=(",", ":")).encode()
        (args.out / f"{phase}.json.gz").write_bytes(gzip.compress(raw, mtime=0))


if __name__ == "__main__":
    main()
