"""Repeat the 16-ID shared split, its neighbors and short reads on the original executables."""
import argparse
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-merge-20261213"))
from cached import measure, run

measure.CASES = {
    **{f"sharesplit{n}": 160000 for n in range(14, 19)},
    "slicesplit16": 160000, "sharesingle16": 160000, "shareeight16": 160000,
    "readones4": 160000, "readones9": 160000, "readpairs4": 160000, "readnine1": 160000,
}
measure.MODES = {"cpu": 24}

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--capture", type=int, metavar="SECOND_CPU")
    options.add_argument("--results", type=Path, default=HERE / "validation" / "generated")
    args = parser.parse_args()
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different available CPU")
    if run("neighbors", first) == run("neighbors-repeat", second):
        raise ValueError("need two CPUs")
