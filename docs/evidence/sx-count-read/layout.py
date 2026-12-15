"""Check shared retention and a full slice read in two generated consumers."""
from itertools import permutations
from pathlib import Path
import sys

from recheck import repeat


def longer():
    orders = list(permutations(repeat.ROLES))
    for i, order in enumerate(orders + orders[::-1]):
        yield i, "split", "slice-first", 5001, order


def main(root, run):
    for program in ("small", "same"):
        repeat.KEYS = [("sx", "shared-keep"), ("sx", "slice-read")]
        if program == "same":
            repeat.KEYS.extend([("split", "slice-first"), ("mixed-8", "shared-read"),
                                ("next-0", "slice-first")])
        folder = root if program == "small" else root / program
        print(program, flush=True)
        if run:
            repeat.run(folder)
        repeat.replay(folder)
    print("long", flush=True)
    repeat.KEYS = [("split", "slice-first")]
    repeat.schedule = longer
    if run:
        repeat.run(root / "long")
    repeat.replay(root / "long")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        main(Path(sys.argv[2]), True)
    elif len(sys.argv) < 3:
        main(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent / "layout", False)
    else:
        raise SystemExit("layout.py [RESULTS] or layout.py run RESULTS")
