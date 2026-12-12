"""Separate generated scalar costs with unchanged ownership on both peers."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "long-varint-20261212"))
from measure_widths import check_hashes, compare, measure, read_or_capture

STAGES = ("set", "setsize", "setbuffer", "size", "buffer", "owned", "scalar", "batch")
compare.CASES[:] = [(op, width) for op in STAGES for width in range(1, 11)]
compare.CASES.extend((op, n) for op in ("name", "map") for n in (1, 127, 128, 16383, 16384))
compare.CASES.extend((op, 64) for op in ("emit", "cached", "first", "warm"))
measure.TARGETS = {(op, w) for op in ("setsize", "setbuffer", "scalar") for w in (8, 9, 10)}


def iterations(op):
    return {"size": 2_000_000, "set": 2_000_000, "buffer": 500_000,
            "setsize": 1_000_000, "setbuffer": 500_000,
            "owned": 250_000, "scalar": 250_000, "batch": 12_000,
            "name": 20_000, "map": 20_000}.get(op, 60_000)


compare.iterations = iterations


def check_ownership(data, peers):
    rows = compare.verify(data, peers)
    for (op, w, peer), (_, _, calls, size) in rows.items():
        if op in STAGES and op != "batch":
            expected = (1, 1 + w) if op in ("owned", "scalar") else (0, 0)
            if (calls, size) != expected:
                raise ValueError(f"unexpected {op} {w} allocations for {peer}: {calls}, {size}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else HERE
    peers = ("base",) if args.which == "before" else compare.PEERS
    data = read_or_capture(directory / (args.which + ".json"), args.run, compare.capture, peers)
    check_hashes(data, peers)
    check_ownership(data, peers)
    compare.report(data, peers)
    if args.which == "samples":
        before = json.loads((directory / "before.json").read_text())
        check_hashes(before, ("base",))
        if not measure.compare_costs(data, before):
            raise SystemExit(1)
