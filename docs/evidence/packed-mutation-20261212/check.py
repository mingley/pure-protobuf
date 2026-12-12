"""Replay or collect PK-32d with the PK-32c matrix and serialized destinations."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-scalar-copy-20261212"))
import measure

# Keep all prior cells and the same timing, allocator and Callgrind checks.
compare, repeat = measure.compare, measure.repeat
compare.CASES.extend((op, n) for op in ("edit", "emit", "cached") for n in (1, 64, 256))
measure.TARGETS = {("reuse", 64), ("reuse", 256), ("edit", 64)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "repeat"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else HERE
    path = directory / (args.which + ".json")
    peers = ("base",) if args.which == "before" else compare.PEERS
    if args.run:
        if path.exists():
            parser.error(f"{path} already exists")
        data = list(repeat.capture()) if args.which == "repeat" else compare.capture(peers)
        with path.open("x") as out:
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(path.read_text())
    if args.which == "repeat":
        repeat.report(data)
    else:
        compare.report(data, peers)
        if args.which == "samples":
            before = json.loads((directory / "before.json").read_text())
            if not measure.compare_costs(data, before):
                raise SystemExit(1)


if __name__ == "__main__":
    main()
