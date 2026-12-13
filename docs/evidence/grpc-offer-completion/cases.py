"""Repeat the four-reply diagnostic on both transports with separate processes."""

import argparse
import gzip
import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-offer-trace-20261211"))
import capture  # reuse the fixed CPU placement, process cleanup and report reader

DRIVER = "8aa58c25fa286b7bbff558871f58a17a35e3f525f08381b5a590aef4f9e64bd6"


def jobs():
    base = next(capture.jobs())
    pairs = [("native", "native"), ("tonic", "native"),
             ("tonic", "tonic"), ("native", "tonic")]
    for block, order in enumerate((pairs, pairs[::-1], pairs[2:]), 1):
        # Two reversed passes, then a slower peer with more demand than slots.
        rate, count, gap = (8000, 4096, 0) if block < 3 else (2000, 256, 10)
        for client, server in order:
            server_args = [s for s in base["server"]
                           if not s.startswith(("--transport=", "--reply-gap-ms="))]
            client_args = [s for s in base["client"] if not s.startswith(
                ("--transport=", "--rate=", "--rpc-count=", "--trace-offers="))]
            yield dict(block=block, role=client, peer=server, rate=rate, count=count, gap_ms=gap,
                       server=server_args + [f"--transport={server}", f"--reply-gap-ms={gap}"],
                       client=client_args + [f"--transport={client}", f"--rate={rate}",
                                              f"--rpc-count={count}", f"--trace-offers={count}"])


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("out", type=Path)
    args = p.parse_args()
    if args.out.exists() or os.environ.get("LD_PRELOAD") or not {1, 4} <= os.sched_getaffinity(0):
        p.error("choose a new path and use CPUs 1 and 4 with no preload hooks")
    if capture.digest(Path(capture.__file__)) != DRIVER:
        p.error("the offer trace driver changed")
    binary = args.binary.resolve()
    data = dict(binary=capture.digest(binary), cases=capture.digest(Path(__file__)), driver=DRIVER,
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(), cells=[])
    for job in jobs():
        row = capture.capture(binary, job)
        if capture.digest(binary) != data["binary"]:
            raise RuntimeError("binary changed during capture")
        data["cells"].append(row)
        print(job["block"], job["role"], job["peer"], row["metrics"]["successful_rpcs"], flush=True)
    with args.out.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
