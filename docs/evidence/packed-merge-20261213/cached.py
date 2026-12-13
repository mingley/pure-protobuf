"""Longer timing controls using the original binaries from each comparison."""
import argparse
import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-construction-20261211"))
import measure

measure.CASES = {f"cachedblend{n}": 1500000 if n <= 32 else 250000 for n in (4, 8, 16, 32, 256)}
measure.MODES = {"cpu": 24}


def run(stem, cpu):
    path = Path(stem + ".csv")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        measure.capture(path, "trial")
    elif not path.exists():
        path = Path(stem + ".csv.gz")
    meta = json.loads(Path(stem + ".json").read_text())
    original = json.loads(Path("paired.json").read_text())
    if meta["sha256"] != original["sha256"]:
        raise ValueError("cached controls must run on the original executables")
    print("CPU", meta["cpu"], "throttles", meta["cgroup_delta"].get("nr_throttled"))
    measure.report(path)
    return meta["cpu"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--capture", type=int, metavar="SECOND_CPU")
    mode.add_argument("--results", type=Path, default=HERE / "generated")
    shape = parser.add_mutually_exclusive_group()
    shape.add_argument("--single", action="store_true", help="repeat the first direct append on empty storage")
    shape.add_argument("--aligned", action="store_true", help="separate alignment diagnostic")
    args = parser.parse_args()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different available CPU")
    stem = "cached"
    repeat = "repeat"
    if args.single:
        stem, repeat = "single", "single-repeat"
        measure.PEERS = ("wire", "slice")
        measure.CASES = {"fresh1": 400000}
    if args.aligned:
        # Include instruction and allocation checks with this independent build.
        stem = "paired"
        measure.CASES.update(frame1024=8000, frame1025=8000)
        measure.MODES.update(ir=2, alloc=2)
    cpu = run(stem, first)
    measure.MODES = {"cpu": 24}
    if cpu == run(repeat, second):
        raise ValueError("use two CPUs")
