"""Repeat the six slower reads and the small-payload targets on the original binaries."""
import argparse
import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-construction-20261211"))
import measure

measure.CASES = {
    "slicesingle9": 100000, "slicesingle16": 100000, "slicesingle256": 16000,
    "sliceeight16": 64000, "sharethree6": 100000, "shareeight24": 64000,
    "readones1": 160000, "readones4": 160000, "readones16": 160000, "readpairs4": 160000,
}
measure.MODES = {"cpu": 24}

def run(stem, cpu):
    path = Path(stem + ".csv")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        measure.capture(path, "trial")
    elif not path.exists():
        path = Path(stem + ".csv.gz")
    meta = json.loads(path.with_name(stem + ".json").read_text())
    print("CPU", meta["cpu"], "throttles", meta["cgroup_delta"].get("nr_throttled"))
    measure.report(path)
    return meta


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--capture", type=int, metavar="SECOND_CPU")
    options.add_argument("--results", type=Path, default=HERE / "generated")
    args = parser.parse_args()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different available CPU")
    a = run("controls", first)
    b = run("controls-repeat", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("repeat on another CPU using the same executables")
    if Path("paired.json").exists():
        if json.loads(Path("paired.json").read_text())["sha256"] != a["sha256"]:
            raise ValueError("controls must use the original builds")
