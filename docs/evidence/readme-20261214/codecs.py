"""Build and capture three complete, owned-output surveys from a clean checkout."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import runpy
import subprocess
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("revision", help="full Git SHA of the clean checkout in the current directory")
parser.add_argument("output", type=Path, help="new directory for codec samples")
args = parser.parse_args()
summary = runpy.run_path("tonic-bench/summary.py")


def read(*cmd):
    return subprocess.check_output(cmd, text=True).strip()


def check_tree():
    if read("git", "status", "--porcelain") or read("git", "rev-parse", "HEAD") != args.revision:
        raise ValueError("run from the named commit with a clean tree")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def throttle():
    return {k: int(v) for k, v in (line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())
            if k in ("nr_throttled", "throttled_usec")}


check_tree()
if len(os.sched_getaffinity(0)) != 1:
    raise ValueError("bind this script to one CPU with taskset")
args.output.mkdir(parents=True, exist_ok=False)
cmd = ["cargo", "build", "--locked", "--release", "--manifest-path", "tonic-bench/Cargo.toml",
       "--features", "owned-output", "--message-format=json"]
logs = subprocess.check_output(cmd, env={**os.environ, "PURE_PROTOBUF_CHECKED_V4": "1"}, text=True)
binary, = [Path(m["executable"]) for m in map(json.loads, logs.splitlines())
           if m.get("executable") and m["target"]["name"] == "tonic-bench"]
record = {
    "commit": args.revision, "command": cmd, "PURE_PROTOBUF_CHECKED_V4": "1",
    "binary_sha256": sha(binary), "lock_sha256": sha(Path("tonic-bench/Cargo.lock")),
    "cpu": next(iter(os.sched_getaffinity(0))), "kernel": platform.release(),
    "compiler": read("rustc", "-V"), "protoc": read("protoc", "--version"),
    "model": next(s.split(":", 1)[1].strip() for s in Path("/proc/cpuinfo").read_text().splitlines()
                  if s.startswith("model name")), "processes": [],
}
for n in range(1, 4):
    check_tree()
    before = throttle()
    start = time.monotonic()
    text = subprocess.check_output([binary], text=True)
    elapsed = time.monotonic() - start
    delta = {k: v - before[k] for k, v in throttle().items()}
    report = summary["read_report"](text)
    if report["allocation_counts"] or report["pbrs_prost_encode_output"] != "owned":
        raise ValueError("unexpected allocator or output mode")
    raw = json.dumps(report, separators=(",", ":")).encode()
    (args.output / f"raw-{n}.json.gz").write_bytes(gzip.compress(raw, mtime=0))
    record["processes"].append(dict(repeat=n, elapsed_sec=round(elapsed, 2), throttle_delta=delta,
                                    raw_sha256=hashlib.sha256(raw).hexdigest()))
    print("Survey", n, "complete", round(elapsed, 2), "s", delta, flush=True)
check_tree()
if sha(binary) != record["binary_sha256"]:
    raise ValueError("executable changed")
(args.output / "build-and-runs.json").write_text(json.dumps(record, indent=2) + "\n")
