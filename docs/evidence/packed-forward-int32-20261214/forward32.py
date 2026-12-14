"""Measure forwarding and further use of a generated packed int32 field."""
import gzip
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "packed-mixed-write-20261214"
sys.path.insert(0, str(PREVIOUS))
import suffix

suite = suffix.suite
suite.collect.BASE = "1ec3ec9573b93359e83872e145af91a36ce27bce"

panel = {}
for prefix, n in (("sharelate", 9), ("late", 9), ("sharelatefull", 9),
                  ("shareshort", 9), ("sharewide", 5)):
    for op in ("first", "again", "forward", "thenread", "thenedit"):
        panel[f"{prefix}{op}{n}"] = 2048
for key in ("sharelateparse9", "sharelateread9", "sharelatereadedit9",
            "sharelatefirst10", "sharelatefirst14", "sharelastnegfirst9",
            "sharelastmaxfirst9", "sharefullforward16", "sharerearreadedit26"):
    panel[key] = 2048

if suffix.mixed.controls:
    suite.HERE = HERE / "controls"
    # Keep name, shape and iteration counts for every prior work control.
    for group in ("", "edges"):
        with gzip.open(PREVIOUS / group / "new/work.json.gz") as f:
            for key in json.load(f)["rows"]:
                suite.cases.setdefault(key.split("/")[0], 2048)
    for key in panel:
        suite.cases.pop(key, None)
elif suffix.mixed.short.decode.int32.original:
    suite.HERE = HERE / "original"
else:
    suite.HERE = HERE
    suite.cases.clear()
    suite.cases.update(panel)

if __name__ == "__main__":
    suite.main()
