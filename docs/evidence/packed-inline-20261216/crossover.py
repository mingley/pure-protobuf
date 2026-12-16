"""Compare full-feature mixed and setter-free consumers in balanced A/A/B blocks."""
from pathlib import Path
import hashlib
import json
import subprocess
import sys

import controls
from common import measure

if not __debug__:
    raise SystemExit("Run without -O")

controls.CASES = ("parse16", "parse256", "isolated16", "isolated256",
                  "constset16", "constset256", "cached16", "append16")


def check(case, arm, block):
    name = "natural" if arm == "new" else "base"
    if case.startswith("isolated"):
        count = case[len("isolated"):]
        n = measure.CASES["parse" + count]
        out = subprocess.check_output(
            [f"./{name}.isolated", "pbrs", "parse", count, str(n)], text=True
        )
        cpu, wall, _, _ = out.strip().split(",")
    else:
        n, cpu, wall, *_ = measure.sample(name, "pbrs", case, "cpu", block)
    return [int(cpu) / n, int(wall) / n]


controls.check = check
if "--capture" in sys.argv:
    files = [f"{arm}.{file}" for arm in ("base", "natural") for file in ("time", "isolated")]
    hashes = {key: hashlib.sha256(Path(key).read_bytes()).hexdigest() for key in files}
    Path("hashes.json").write_text(json.dumps(hashes, indent=2) + "\n")
    controls.capture()
controls.report()
