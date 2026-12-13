"""Revisit the four repeat regressions with both branches linked together."""
from pathlib import Path
import json
import sys

import linked

linked.CASES = [
    ("controls", "parse", 1, 320000),
    ("controls", "negative", 256, 24000),
    ("controls", "readnegative", 256, 16000),
    ("segments", "parseeight", 16, 80000),
]
if sys.argv[1:] == ["--capture"]:
    data = linked.capture()
    with Path("extra.json").open("x") as out:
        json.dump(data, out)
        out.write("\n")
else:
    data = json.loads(Path("extra.json").read_text())
if data["sha256"] != json.loads(Path("linked.json").read_text())["sha256"]:
    raise ValueError("different diagnostic binaries")
linked.report(data)
