"""Replay or run the generated varint size comparison."""
import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "varint-writes-20261212"))
import writes


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "orders", "mixed", "sweep"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else HERE
    if args.which in ("before", "samples"):
        targets = {("setsize", w) for w in range(3, 11)}
        writes.costs(args.which, directory, args.run, targets=targets)
    elif args.which == "sweep":
        sys.path.insert(0, str(HERE.parent / "long-varint-20261212"))
        import measure_widths

        measure_widths.HERE = HERE
        measure_widths.run("sweep", args.run)
    else:
        extra = [("setsize", w, 4_000_000) for w in range(1, 11)]
        writes.timings(args.which, directory, args.run, extra_fixed=extra)
