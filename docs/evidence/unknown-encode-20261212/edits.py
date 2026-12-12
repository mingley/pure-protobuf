"""Replay or run the generated owned output comparison."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "varint-writes-20261212"))
import writes


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "orders", "mixed", "sweep", "output"))
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--run", action="store_true")
    source.add_argument("--data-dir", type=Path, default=HERE,
                        help="directory of saved JSON files to replay")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else args.data_dir
    if args.which in ("before", "samples"):
        targets = {("scalar", 3)}
        writes.costs(args.which, directory, args.run, targets=targets)
    elif args.which == "output":
        sys.path.insert(0, str(HERE.parent / "varint-size-20261212"))
        import output

        path = directory / "output.json"
        if args.run:
            with path.open("x") as out:
                json.dump(output.capture(), out, separators=(",", ":"))
                out.write("\n")
        output.report(json.loads(path.read_text()))
    elif args.which == "sweep":
        sys.path.insert(0, str(HERE.parent / "long-varint-20261212"))
        import measure_widths

        measure_widths.HERE = directory
        measure_widths.run("sweep", args.run)
    else:
        extra = [("setsize", w, 4_000_000) for w in range(1, 11)]
        writes.timings(args.which, directory, args.run, extra_fixed=extra)
