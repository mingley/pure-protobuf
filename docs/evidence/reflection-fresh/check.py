"""Check measured payload slices against the wire lengths and each other."""
import csv
import json
from pathlib import Path
import sys

folder = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent


def counts(label):
    costs = json.loads((folder / f"{label}.json").read_text())
    with (folder / f"{label}.csv").open() as file:
        values = {}
        for row in csv.DictReader(file):
            key = row["case"] + "/" + row["operation"]
            assert key not in values and int(row["wire_bytes"]) == costs[key][0]
            values[key] = int(row["emit_calls"]), int(row["emit_bytes"])
    assert len(values) == 104
    return values


old, control, new = map(counts, ("current", "growth", "direct"))
assert old.keys() == new.keys() and control == new
for key, (calls, nbytes) in old.items():
    saved = 0
    if key.startswith("payload-") and key.endswith("/fresh"):
        saved = int(key.split("/")[0].split("-")[1])
    assert new[key] == (calls - int(saved > 0), nbytes - saved), key
print("Checked 52 fresh and 52 reused outputs per build")
