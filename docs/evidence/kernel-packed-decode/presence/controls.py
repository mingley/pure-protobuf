"""Summarize eight compiled public parse calls for each proto2 control."""
from pathlib import Path
import json
import re
import sys

work = Path(sys.argv[1])
for arm in ("base", "fast"):
    for case in ("leaf", "prefix", "nested", "first", "absent", "repeated"):
        trace = (work / arm / f"{case}.cg").read_text()
        total = int(re.search(r"^summary: (\d+)", trace, re.M)[1])
        if total <= 0:
            raise ValueError(case)
        print(json.dumps(dict(arm=arm, case=case, instructions=total / 8)))
