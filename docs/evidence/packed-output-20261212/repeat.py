"""Repeat the packed output cases on three CPUs, alternating the build order."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-mutation-20261212"))
import recheck

CASES = [
    ("emit", 64, 100_000), ("emit", 256, 40_000),
    ("cached", 64, 100_000), ("cached", 256, 40_000),
    ("short", 64, 240_000), ("short", 256, 100_000),
    ("double", 256, 80_000), ("negative", 256, 16_000),
    ("widths", 256, 20_000), ("first", 64, 55_000),
    ("emit", 1, 800_000), ("emit", 8, 400_000),
    ("warm", 64, 1_300_000), ("edit", 64, 4_000_000),
    ("roundtrip", 64, 80_000), ("short", 9, 500_000),
    ("short", 16, 450_000), ("short", 17, 400_000), ("short", 32, 320_000),
    ("nine", 64, 50_000), ("edge", 64, 180_000), ("emit", 1024, 10_000),
]

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    if args.run:
        with Path("repeat.json").open("x") as out:
            rows = list(recheck.capture(CASES))
            json.dump(rows, out, separators=(",", ":"))
            out.write("\n")
    else:
        rows = json.loads((HERE / "repeat.json").read_text())
    recheck.report(rows, CASES)
