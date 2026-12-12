"""Replay PK-14c's 20 small-vector controls through the extended driver."""
import argparse
import json
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-direct-20261212"))
import controls

LABELS = ("base", "direct", "guard", "both", "split", "prost")


def capture(path):
    rows = [{"case": case} for case in controls.SMALL]
    with tempfile.TemporaryDirectory() as tmp:
        for label in LABELS:
            for row in rows:
                row[label] = controls.instructions(Path(tmp) / "cost", row["case"], label)
    with path.open("x") as file:
        json.dump(rows, file, separators=(",", ":"))
        file.write("\n")


def report(path):
    print("case | whole-iteration instructions (change vs base)", *LABELS)
    for case, row in zip(controls.SMALL, json.loads(path.read_text()), strict=True):
        counts = {label: (row[label][1] - row[label][0]) / 100 for label in LABELS}
        if tuple(row["case"]) != case or min(counts.values()) <= 0:
            raise ValueError(case)
        print(*case, *(f"{n:.2f} ({n/counts['base']-1:+.2%})" for n in counts.values()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.run:
        capture(args.path)
    report(args.path)
