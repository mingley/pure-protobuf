"""Measure mixed packed int32 fields and retain the previous work controls."""
import gzip
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "packed-short-read-20261214"
sys.path.insert(0, str(PREVIOUS))
controls = sys.argv[1:2] == ["controls"]
import short

suite = short.suite
suite.collect.BASE = "4bcc532f64f760a2545ef0aa86522fadf7426006"

# Each late run ends in 128. In a short run every value is 127.
panel = {}
for group, sizes in (("sharelate", (8, 9, 10, 14, 15)), ("late", (9,)),
                     ("sharelatefull", (9,)), ("shareshort", (9,)),
                     ("sharewide", (5,))):
    for n in sizes:
        for op in ("read", "first", "forward", "readedit"):
            panel[f"{group}{op}{n}"] = 2048
for key in ("sharefullforward16", "shareshortfullforward9", "sharenegativefullfirst16",
            "sharerearreadedit24", "sharerearreadedit25", "sharerearreadedit26",
            "sharesplitread16", "shareoverread1"):
    panel[key] = 2048

if controls:
    suite.HERE = HERE / "controls"
    # Measure work once per case in the union of the previous main and
    # boundary panels. Only selected cases need another timing run.
    with gzip.open(PREVIOUS / "old/work.json.gz") as f:
        for key in json.load(f)["rows"]:
            suite.cases.setdefault(key.split("/")[0], 2048)
    for key in panel:
        suite.cases.pop(key, None)
elif short.decode.int32.original:
    suite.HERE = HERE / "original"
else:
    suite.HERE = HERE
    suite.cases.clear()
    suite.cases.update(panel)

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        short.decode.int32.forward.stages()
    else:
        suite.main()
