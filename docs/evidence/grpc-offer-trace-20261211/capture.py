"""Replay two SB-27b rates with admission tracing and a separate slow-server control."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
TEMPLATE = HERE.parent / "grpc-client-four-reply-20261211" / "timing.json.gz"
TEMPLATE_HASH = "cc84b8c4aef4c40f560b18505a95a2c835f9853e511ead69475c5ee2d8440361"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def jobs():
    if digest(TEMPLATE) != TEMPLATE_HASH:
        raise ValueError("SB-27b timing template changed")
    rows = json.loads(gzip.decompress(TEMPLATE.read_bytes()))["cells"]
    for gap in (0, 10):
        for row in rows:
            if row["rate"] not in ((2000,) if gap else (2000, 32000)):
                continue
            count = 1024 if gap else 4096
            server = [s if s != "--reply-gap-ms=0" else f"--reply-gap-ms={gap}" for s in row["server_args"]]
            # The load client uses a fixed five-second timeout. The archived
            # --timeout-secs option was ignored. Do not carry the old port over.
            client = [s for s in row["client_args"]
                      if not s.startswith(("--server_addr=", "--timeout-secs=", "--rpc-count="))]
            client += [f"--rpc-count={count}", f"--trace-offers={count}"]
            yield dict(block=row["block"], role=row["role"], rate=row["rate"], gap_ms=gap,
                       count=count, server=server, client=client)


def capture(binary, job):
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "metrics.json"
        server = subprocess.Popen(["taskset", "-c", "4", binary, *job["server"]],
                                  env=env, stdout=subprocess.PIPE, text=True)
        try:
            line = server.stdout.readline().strip()
            if not line.startswith("READY "):
                raise RuntimeError(f"server did not start: {line}")
            ready = dict(s.split("=", 1) for s in line.split()[1:])
            client = subprocess.run(
                ["taskset", "-c", "1", binary, *job["client"],
                 "--server_addr=" + ready["addr"], "--output=" + str(path)],
                env=env, capture_output=True, text=True, timeout=22,
            )
            if not path.exists():
                raise RuntimeError(client.stderr)
            return dict(job=job, ready=ready, exit=client.returncode, stderr=client.stderr.strip(),
                        metrics=json.loads(path.read_bytes()))
        finally:
            server.terminate()
            server.wait(timeout=3)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    if args.out.exists():
        p.error("choose a new output path")
    if os.environ.get("LD_PRELOAD") or not {1, 4} <= os.sched_getaffinity(0):
        p.error("use CPUs 1 and 4 without instrumentation")
    data = dict(binary=digest(args.binary), driver=digest(Path(__file__)),
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(), cells=[])
    for job in jobs():
        if digest(args.binary) != data["binary"]:
            raise RuntimeError("binary changed during capture")
        result = capture(args.binary, job)
        data["cells"].append(result)
        m = result["metrics"]
        print(job["block"], job["role"], job["rate"], job["gap_ms"], m["successful_rpcs"],
              m["queue_overflows"], flush=True)
        args.out.write_bytes(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
