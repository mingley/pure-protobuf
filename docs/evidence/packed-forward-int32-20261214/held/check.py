"""Inspect exploratory screening runs rejected before the main comparison."""
import gzip
import json
from pathlib import Path

root = Path(__file__).resolve().parent
with gzip.open(root.parent / "old/work.json.gz") as f:
    baseline = json.load(f)
with gzip.open(root.parent / "controls/old/work.json.gz") as f:
    controls = json.load(f)
assert baseline["sha256"] == controls["sha256"]
original = baseline["rows"] | controls["rows"]


def work(row):
    (first, second), (short, long) = row
    assert [2 * n for n in first] == second
    return (long - short) / 500, first[0] / 500, first[1] / 500


for panel in sorted(root.glob("*.json.gz")):
    with gzip.open(panel) as f:
        trial = json.load(f)
    assert trial["base"] == baseline["base"]
    failed = 0
    for key, result in trial["rows"].items():
        before, after = work(original[key]), work(result)
        if any(b > 1.01 * a for a, b in zip(before, after)):
            print(key, before, after)
            failed += 1
    assert failed
    print(panel.name, failed, "over budget in", len(trial["rows"]))
