"""Check both fixture orders, allocator attribution and fresh/reused slice totals."""
import csv
import json
from pathlib import Path
import sys

if len(sys.argv) > 2 or not __debug__:
    sys.exit("usage: python3 -B check.py [MEASUREMENT_DIRECTORY]")
folder = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent


def read(name):
    return json.loads((folder / f"{name}.json").read_text())


def slices(label):
    counts = {}
    with (folder / f"{label}.csv").open() as file:
        for row in csv.DictReader(file):
            key = row["case"] + "/" + row["operation"]
            assert key not in counts and int(row["wire_bytes"]) == costs[label][key][0]
            counts[key] = int(row["emit_calls"]), int(row["emit_bytes"])
    assert len(counts) == 104
    return counts


labels = ("current", "growth", "direct")
costs = {side + suffix: read(side + suffix) for suffix in ("", "-last") for side in labels}
for label, measurements in costs.items():
    assert len(measurements) == 156 and list(measurements) == list(costs["current"])
    for key, (size, ir, requests, allocated) in measurements.items():
        assert ir > 0 and size == costs["current"][key][0]
        assert [requests, allocated] == costs[label.removesuffix("-last")][key][2:]
for suffix in ("", "-last"):
    before = costs["current" + suffix]
    for side in ("growth", "direct"):
        after = costs[side + suffix]
        losses = []
        for key, (_, ir, requests, allocated) in before.items():
            _, new_ir, calls, amount = after[key]
            assert calls <= requests and amount <= allocated, (side, key)
            if 100 * new_ir > 101 * ir:
                losses.append(key)
        target = "child-words/fresh"
        assert 100 * after[target][1] <= 98 * before[target][1]
        print(side + suffix, "instruction increases above 1%", losses)
        if side == "growth":
            assert not losses

parts = read("realloc")
assert set(parts) == {"several-15/fresh", "several-16/fresh"}
for case, counts in parts.items():
    assert counts.keys() == costs.keys()
    for label, row in counts.items():
        assert sum(row) == costs[label][case][1]
        print(case, label, "realloc Ir / write", row[0] / 256)

old, new, control = map(slices, labels)
assert old.keys() == new.keys() and control == new
for key, (calls, nbytes) in old.items():
    if key == "child-words/fresh":
        assert new[key] == (calls - 1, nbytes - 1027)
    else:
        assert new[key] == old[key], key
print("Checked costs in both orders, plus 52 fresh and 52 reused slice counts per writer")
