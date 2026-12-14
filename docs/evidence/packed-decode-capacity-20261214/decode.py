"""Replay matched generated messages, with payload sizes around 160 bytes."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-int32-write-20261214"))
import int32

suite = int32.forward.prior
suite.collect.BASE = "ab6a6e33958646d1961d34e90fbae38c4605e61d"
suite.HERE = HERE / "original" if int32.original else HERE

if sys.argv[1:2] == ["controls"]:
    del sys.argv[1]
    suite.HERE = HERE / "controls"
    # The suffix is the number of IDs. Include the late two-byte controls
    # and the neighboring width, sign and growth boundaries.
    inputs = {
        "late": (7, 8, 9, 10, 15, 16, 17, 31, 32, 33),
        "negative": (1, 2, 4, 7, 8, 9, 10, 12, 15, 16, 17, 31, 32, 33, 64, 128),
        "nine": (9, 10, 25, 78, 79, 80),
        "eight": (17, 18, 19, 87, 88, 89),
        "few": (12, 13, 54, 123, 124, 125),
        "short": (89, 90, 91, 159, 160, 161),
        "wide": (44, 45, 46, 79, 80, 81),
        "zig": (16, 17, 18, 28, 29, 30),
    }
    suite.collect.CASES = suite.cases = {
        f"share{pattern}{op}{n}": 2048
        for pattern, sizes in inputs.items() for n in sizes
        for op in ("first", "read")
    }
elif not int32.original:
    for pattern, sizes in (("front", (24, 25, 26)), ("rear", (24, 25, 26)),
                           ("negative", (15, 16, 17)), ("plus", (17,))):
        for n in sizes:
            for op in ("first", "read", "readedit", "forward"):
                suite.cases[f"share{pattern}{op}{n}"] = 2048
    for op in ("first", "forward", "read", "readedit"):
        suite.cases[f"negativefull{op}16"] = 2048
    suite.cases["sharenegativefullread16"] = 2048

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        int32.forward.stages()
    else:
        suite.main()
