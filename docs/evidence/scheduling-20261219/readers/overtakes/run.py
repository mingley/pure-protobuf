"""Measure stream admission order. Never compare rates from the instrumented binary."""
import argparse
import fcntl
import gzip
import json
import os
from pathlib import Path
import random
import shutil
import sys

import admission_trace

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "admission-queue" / "indexed"))
import load  # noqa: E402

CASES = load.CASES[:4]


def record(args, block, case):
    name = f"{block}-{case[0]}"
    raw = args.directory / (name + ".csv")
    packed = raw.with_suffix(".csv.gz")
    dest = raw.with_suffix(".json")
    if any(p.exists() for p in (raw, packed, dest)):
        raise FileExistsError(name)
    with load.fixed_peer(args, case[2]) as addr:
        load.ENV["PBRS_ADMISSION_TRACE"] = str(raw)
        try:
            client = load.run_client(args, "indexed", addr, case)
        finally:
            del load.ENV["PBRS_ADMISSION_TRACE"]
    with raw.open() as stream:
        rows, calls = admission_trace.read(stream)
    summary = admission_trace.summarize(rows, calls, client["metrics"])
    row = dict(block=block, case=case, client=client, summary=summary,
               trace_sha256=load.digest(raw), binaries=args.identity)
    with raw.open("rb") as source, gzip.open(packed, "xb", compresslevel=1) as output:
        shutil.copyfileobj(source, output)
    raw.unlink()
    with dest.open("x") as output:
        json.dump(row, output, separators=(",", ":"))
    print(name, client["status"], summary["committed"], summary["blocked_committed"],
          summary["blocked_overtaken"], summary["without_commit"], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path, help="Unmodified Tonic server")
    parser.add_argument("indexed", type=Path, help="Instrumented native client")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--server-cpus", default="0,1")
    parser.add_argument("--client-cpus", default="2,3")
    parser.add_argument("--blocks", type=int, default=6)
    args = parser.parse_args()
    load.ENV.pop("PBRS_ADMISSION_TRACE", None)
    args.identity = dict(server=load.digest(args.before), probe=load.digest(args.indexed),
                         server_cpus=args.server_cpus, client_cpus=args.client_cpus)
    args.directory.mkdir(parents=True, exist_ok=False)
    with open(os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock"), "a") as lock:
        for block in range(args.blocks):
            order = CASES.copy()
            random.Random(8014 + block).shuffle(order)
            for case in order:
                fcntl.flock(lock, fcntl.LOCK_EX)
                try:
                    record(args, block, case)
                finally:
                    fcntl.flock(lock, fcntl.LOCK_UN)


if __name__ == "__main__":
    main()
