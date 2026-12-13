"""Check the deterministic PK-18d criteria and show paired CPU changes."""
import json
from pathlib import Path
from statistics import median
import sys

folder = Path(sys.argv[1])


def read(name):
    return json.loads((folder / (name + ".json")).read_text())


base, trial = read("base"), read("trial")
captures = read("runs"), read("repeat")
targets = {f"{kind}/{mode}" for kind in ("words", "double") for mode in ("fresh", "reuse")}
if len(base) != 28 or base.keys() != trial.keys() or not targets <= base.keys():
    sys.exit("missing cases")
failed = []
for key, (size, instructions, calls, requested) in base.items():
    length, after, allocations, amount = trial[key]
    limit = 98 if key in targets else 101
    if (length != size or 100 * after > limit * instructions or
            allocations > calls or amount > requested):
        failed.append(key)
    cpu = [median(block["base"][key][2] / block["trial"][key][2] for block in blocks)
           for blocks in captures]
    if key in targets or min(cpu) < 1:
        print(key, "CPU base/trial", *(f"{ratio:.3f}" for ratio in cpu))
if failed:
    sys.exit(f"failed cost controls: {failed}")
print("All four targets save at least 2% Ir. All 28 pass the 1% Ir and allocation checks.")
