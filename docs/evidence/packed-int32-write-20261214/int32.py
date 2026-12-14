"""Keep the PK-04ar forwarding suite and add int32 width and length controls."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-forwarding-20261214"))
original = sys.argv[1:2] == ["original"]
import forward

# Configure the existing collector before its reporter derives the case keys.
forward.prior.collect.BASE = "6ae62ab53f0ba2fb572f9e7149666564a2ae96e8"
forward.prior.HERE = HERE / "original" if original else HERE
if not original:
    for values in ("wide", "negative", "mixed", "late"):
        for op in ("first", "forward", "readedit", "hot"):
            forward.cases[f"share{values}full{op}16"] = 2048 if op == "first" else 3000
        forward.cases[f"share{values}forward128"] = 1400
    for n in (1, 7, 8, 9, 15, 17, 32, 63, 64, 128, 512):
        forward.cases[f"shareshortforward{n}"] = 8000 if n < 32 else 1800
    for n in (8, 9, 15, 17, 32, 128):
        forward.cases[f"shareshortfirst{n}"] = 2048

if __name__ == "__main__":
    if sys.argv[1:] == ["stages"]:
        forward.stages()
    else:
        forward.prior.main()
