"""Compare first writes around packed int32 buffer growth boundaries."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-mixed-read-20261214"))
import mixed

suite = mixed.suite
suite.collect.BASE = "2213ac4edf8d7bee09772aebc49bb7a8bac8017f"

# Each size includes the suffix. "both" ends with 128, -1.
panel = {}
for group, sizes in (("sharelate", (8, 9, 10, 16, 17, 18)),
                     ("sharelastneg", (8, 9, 10, 16, 17, 18)),
                     ("sharelastmax", (9, 16, 17)), ("shareboth", (10, 17)),
                     ("late", (9,)), ("sharelatefull", (9,)),
                     ("shareshort", (9,))):
    for n in sizes:
        for op in ("first", "forward", "readedit"):
            panel[f"{group}{op}{n}"] = 2048
for key in ("sharelateread9", "sharelatefullread9", "shareshortread9",
            "sharelatefirst14", "sharelatefirst15", "sharewidefirst5",
            "sharenegativefullfirst16", "sharefullforward16",
            "sharerearreadedit26", "sharesplitread16", "shareoverread1"):
    panel[key] = 2048

if sys.argv[1:2] == ["edges"]:
    del sys.argv[1]
    suite.HERE = HERE / "edges"
    suite.cases.clear()
    # Five- and ten-byte final values on both sides of a growth boundary.
    for group, sizes in (("lastmax", (10, 11, 12, 13, 14, 15, 18, 19, 28, 29, 30, 31, 32, 33)),
                         ("lastneg", (19, 22, 23, 24, 31, 32, 33, 34))):
        for n in sizes:
            suite.cases[f"share{group}first{n}"] = 2048
elif mixed.controls:
    suite.HERE = HERE / "controls"
    # Restore the previous timing panel alongside the earlier work cases.
    suite.cases.update(mixed.panel)
    for key in panel:
        suite.cases.pop(key, None)
elif mixed.short.decode.int32.original:
    suite.HERE = HERE / "original"
else:
    suite.HERE = HERE
    suite.cases.clear()
    suite.cases.update(panel)

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        mixed.short.decode.int32.forward.stages()
    else:
        suite.main()
