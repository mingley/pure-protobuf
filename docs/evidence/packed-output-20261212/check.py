"""Compare the generated int64 consumer with pbrs before the change and with Prost."""
import argparse
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-copy-20261212"))
import compare

# Keep copy, parse, read, append, round trip and unrelated string controls.
compare.CASES.extend((op, n) for op in ("edit", "emit", "cached", "short", "double",
                                        "negative", "widths", "warm", "first")
                     for n in (1, 64, 256))
compare.CASES.extend((op, n) for op in ("emit", "short", "negative") for n in (2, 8, 17, 65))
compare.CASES.extend((op, n) for op in ("short", "negative", "widths") for n in (9, 10))
compare.CASES.extend([("nine", 64), ("edge", 64), ("emit", 129), ("short", 1024), ("emit", 1024)])
compare.CASES.extend([("short", 15), ("short", 16), ("short", 18), ("short", 32),
                      ("emit", 16), ("negative", 16), ("double", 17)])
TARGETS = {(op, n) for op in ("emit", "cached") for n in (64, 256)}


def check(before, data):
    for capture, peers in ((before, ("base",)), (data, ("base", "candidate"))):
        expected = {f"{peer}.{kind}" for peer in peers for kind in ("cpu", "alloc")}
        binaries = capture["binaries"]
        if binaries.keys() != expected or any(
                not re.fullmatch("[a-f0-9]{64}", digest) for digest in binaries.values()):
            raise ValueError("missing or invalid binary fingerprints")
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
        if (op, n) in TARGETS and requests > count * 0.98:
            missed.append((op, n))
    print("Over 1% (Ir change, extra calls and bytes):", losses)
    print("Missed 2% allocation count improvement:", missed)
    return not (losses or missed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    directory = Path.cwd() if args.run else HERE
    path = directory / (args.which + ".json")
    peers = ("base",) if args.which == "before" else compare.PEERS
    if args.run:
        if path.exists():
            parser.error(f"{path} exists, use a fresh directory")
        data = compare.capture(peers)
        with path.open("x") as out:
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(path.read_text())
    compare.report(data, peers)
    if args.which == "samples" and not check(json.loads((directory / "before.json").read_text()), data):
        raise SystemExit(1)
