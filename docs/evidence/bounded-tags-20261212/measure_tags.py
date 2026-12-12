"""Report or capture changes to the same pbrs parser on canonical tags."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packed-construction-20261211"))
import measure


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--capture")
    parser.add_argument("--long", action="store_true")
    args = parser.parse_args()
    measure.PEERS = ("pbrs",)
    measure.CASES = {
        "key1": 1_500_000, "key2": 800_000, "key5": 500_000,
        "scalar1": 40_000,
        "packed1": 20_000, "packed16": 12_000,
        "unpacked1": 20_000, "unpacked16": 12_000,
    }
    if args.long:
        measure.MODES = {"cpu": 16}
        measure.CASES = {k: 4 * v for k, v in measure.CASES.items()}
    if args.capture:
        if args.file.suffix != ".csv" or args.file.with_suffix(".json").exists():
            parser.error("supply a fresh path ending in .csv")
        measure.capture(args.file, args.capture)
    measure.report(args.file)
