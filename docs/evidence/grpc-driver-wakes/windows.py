"""Hold the nominal schedule length fixed when comparing ready-task rates."""
import argparse
import csv
import gzip
import json
import os
from pathlib import Path
import sys

import results
import wakes


def jobs():
    controls = {j["rate"]: j for j in wakes.jobs()
                if "control" in j and j["block"] == 1 and j["arm"] == "base"}
    # Each setting occupies each position once and follows each other setting once.
    settings = [(r, r * ms // 1000) for r in (2000, 8000) for ms in (512, 2048)]
    for block in range(4):
        for offset in (0, 1, 3, 2):
            rate, count = settings[(offset + block) % 4]
            template = controls[rate]
            args = [f"--rpc-count={count}" if s.startswith("--rpc-count=") else s
                    for s in template["control"]]
            yield {**template, "control": args, "block": block + 1, "count": count}


def sources():
    return {**wakes.sources(), "windows.py": wakes.sweep.measure.digest(Path(__file__))}


def capture(directory, path, build):
    if path.exists() or os.getenv("LD_PRELOAD") or 1 not in os.sched_getaffinity(0):
        raise ValueError("use a new path on Linux with CPU 1 and no preload hooks")
    stats = wakes.sweep.STATS
    data = dict(base=build, sources=sources(), before=stats.read_text(),
                cells=[wakes.run(directory, job) for job in jobs()], after=stats.read_text())
    if data["sources"] != sources() or data["base"] != wakes.sweep.measure.digest(directory / "base"):
        raise ValueError("source or binary changed")
    with path.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def replay(data, build):
    results.check(build == data["base"] and data["sources"] == sources(), "build or source mismatch")
    return results.verify_rows(data["cells"], jobs())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=wakes.HERE / "windows.json.gz")
    parser.add_argument("--bin-dir", type=Path, help="pin fresh results to a local base build")
    parser.add_argument("--capture", action="store_true", help="create the input before replaying it")
    args = parser.parse_args()
    build = results.BUILDS["base"]
    if args.bin_dir:
        build = wakes.sweep.measure.digest(args.bin_dir / "base")
    if args.capture:
        if not args.bin_dir:
            parser.error("use --bin-dir for a new capture")
        capture(args.bin_dir.resolve(), args.input, build)
    rows = replay(json.loads(gzip.decompress(args.input.read_bytes())), build)
    writer = csv.DictWriter(sys.stdout, fieldnames=rows[0].keys())
    writer.writeheader()
    writer.writerows(rows)
