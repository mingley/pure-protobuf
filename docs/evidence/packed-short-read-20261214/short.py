"""Compare generated packed ID operations and inspect the saved results."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-decode-capacity-20261214"))
controls = sys.argv[1:2] == ["controls"]
import decode

suite = decode.suite
suite.collect.BASE = "6a68fdab7192fdc2b795b5925e5f3b06c98342d7"
if controls:
    suite.HERE = HERE / "controls"
    for pattern, sizes in (("short", range(1, 18)), ("late", range(1, 18)),
                           ("wide", range(1, 10)), ("mixed", range(1, 6))):
        for op in ("first", "read", "readedit"):
            for n in sizes:
                suite.cases.setdefault(f"share{pattern}{op}{n}", 2048)
elif decode.int32.original:
    suite.HERE = HERE / "original"
else:
    suite.HERE = HERE
    for pattern, sizes in (("shareshort", (7, 8, 9, 10, 15, 16, 17)),
                           ("short", (9,)), ("shareshortfull", (9,)),
                           ("sharelate", (8, 9)), ("sharewide", (5,))):
        for n in sizes:
            for op in ("first", "read", "readedit", "forward"):
                suite.cases.setdefault(f"{pattern}{op}{n}", 2048)

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        decode.int32.forward.stages()
    else:
        suite.main()
