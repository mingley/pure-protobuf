"""Replay the PK-04as matrix or inspect negative int32 and late-wide boundaries."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-int32-write-20261214"))
import int32

suite = int32.forward.prior
suite.collect.BASE = "562ae6bbb281221d214a0b324d61c5cf86b78cb3"
suite.HERE = HERE / "original" if int32.original else HERE

if sys.argv[1:2] == ["boundaries"]:
    del sys.argv[1]
    import boundaries

    suite.HERE = HERE / "boundaries"
    for n in (1, 2, 3, 4, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 64, 128):
        for op in ("first", "forward"):
            boundaries.cases[f"sharenegative{op}{n}"] = 2048

if sys.argv[1:2] == ["signs"]:
    del sys.argv[1]
    suite.HERE = HERE / "signs"
    suite.collect.CASES = suite.cases = {
        f"share{pattern}first{n}": 2048
        for pattern in ("head", "center", "penultimate", "tail", "sparse", "alternating")
        for n in (8, 9, 10, 16, 17, 33, 128)
    }

if sys.argv[1:2] == ["bulk"]:
    del sys.argv[1]
    suite.HERE = HERE / "bulk"
    suite.collect.CASES = suite.cases = {
        f"sharenegative{op}{n}": 500
        for op in ("first", "forward")
        for n in (512, 2048)
    }

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        int32.forward.stages()
    else:
        suite.main()
