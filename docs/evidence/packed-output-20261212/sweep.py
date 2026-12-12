"""Check allocation calls and requested bytes at neighboring lengths."""
import argparse
import json
from pathlib import Path
from check import compare

OPS = ("emit", "short", "double", "negative", "widths", "nine", "edge")
SIZES = range(1, 261)


def capture():
    # An odd count also tests the changed value at the end of the run.
    return {op: [[compare.run(p, op, n, "alloc", 3) for p in ("base", "candidate")]
                 for n in SIZES] for op in OPS}


def report(data):
    if list(data) != list(OPS):
        raise ValueError("missing or unexpected shape")
    for op in OPS:
        saved = [0, 0]
        for n, (old, new) in zip(SIZES, data[op], strict=True):
            for i, a, b in zip(range(2), old, new, strict=True):
                if a % 3 or b % 3 or not 0 < b <= a:
                    raise ValueError(f"{op} {n} inconsistent or regressed: {old} -> {new}")
                saved[i] += int(b < a)
        print(op, "lengths with fewer calls and lengths with fewer requested bytes:", *saved)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("sweep.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(Path(__file__).with_name("sweep.json").read_text())
    report(data)
