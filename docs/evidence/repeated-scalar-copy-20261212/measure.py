"""Run or replay the PK-32b consumer with tiny, odd and warm copy controls."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-copy-20261212"))
import repeat
import compare

# The original scripts share a case list. Keep their workloads and peer orders.
compare.CASES.extend(("copy", n) for n in (2, 3, 7, 8, 15, 17, 32, 63, 65, 257, 1024))
compare.CASES.extend(("reuse", n) for n in (0, 1, 2, 4, 8, 16, 32, 63, 65, 256, 1024))
TARGETS = {(op, n) for op in ("copy", "reuse") for n in (64, 256)}


def compare_costs(data, before):
    if data["cpu"] != before["cpu"] or not before["binaries"].items() <= data["binaries"].items():
        raise ValueError("baseline CPU or executables changed")
    original = compare.verify(before, ("base",))
    rows = compare.verify(data, compare.PEERS)
    losses, missed = [], []
    for op, n in compare.CASES:
        _, old, count, size = rows[op, n, "base"]
        _, start, calls, amount = original[op, n, "base"]
        if (count, size) != (calls, amount) or abs(old - start) > 1:
            raise ValueError(f"baseline drift on {op} {n}")
        _, new, requests, total = rows[op, n, "candidate"]
        if new > old * 1.01 or requests > count * 1.01 or total > size * 1.01:
            losses.append((op, n, f"{100*(new/old-1):+.2f}% Ir", requests-count, total-size))
        if (op, n) in TARGETS and new > old * 0.98:
            missed.append((op, n))
    print("Over 1% (Ir change, extra calls and bytes):", losses)
    print("Missed 2% Ir improvement:", missed)
    return not (losses or missed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "repeat"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--run", action="store_true")
    mode.add_argument("--bulk", action="store_true", help="replay the rejected bulk-only trial")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else HERE
    name = args.which
    if args.bulk:
        name = {"samples": "bulk", "repeat": "bulk-repeat"}.get(name, name)
    path = directory / (name + ".json")
    peers = ("base",) if args.which == "before" else compare.PEERS
    if args.run:
        if path.exists():
            parser.error(f"{path} exists, use a fresh directory")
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
            if not compare_costs(data, before):
                raise SystemExit(1)


if __name__ == "__main__":
    main()
