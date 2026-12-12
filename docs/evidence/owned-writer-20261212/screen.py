"""Screen owned serialization changes in the standard generated codec driver."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scalar-encode-20261212"))
from stages import compare

CASES = [(op, w) for op in ("scalar", "owned", "buffer", "setbuffer", "batch")
         for w in (1, 2, 3, 8, 10)]


def capture(name):
    binary = Path(name + ".cpu")
    digest = sha256(binary.read_bytes()).hexdigest()
    rows = []
    for op, w in CASES:
        counts = [compare.run(name, op, w, "ir", n) for n in (1024, 2048)]
        rows.append([op, w, counts])
    if sha256(binary.read_bytes()).hexdigest() != digest:
        raise ValueError("executable changed during capture")
    return dict(binary=digest, rows=rows)


def report(name, directory):
    data = json.loads((directory / (name + ".json")).read_text())
    if not re.fullmatch("[0-9a-f]{64}", data["binary"]):
        raise ValueError("invalid executable hash")
    before = json.loads((directory / "before.json").read_text())
    base = compare.verify(before, ("base",))
    print(name, "operation width | current trial | change in instructions")
    failed = []
    for (op, w, (lo, hi)), case in zip(data["rows"], CASES, strict=True):
        if (op, w) != case or not 0 < lo < hi:
            raise ValueError("invalid case or instruction count")
        old = base[op, w, "base"][1]
        new = (hi - lo) / 1024
        change = new / old - 1
        print(op, w, "|", f"{old:.2f}", f"{new:.2f}", "|", f"{change:+.2%}")
        if new > old * (0.98 if case == ("scalar", 3) else 1.01):
            failed.append(case)
    print("Failed cases", failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name", choices=("borrow", "outer"))
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--run", action="store_true")
    source.add_argument("--data-dir", type=Path, default=HERE)
    args = parser.parse_args()
    if args.run:
        with Path(args.name + ".json").open("x") as out:
            json.dump(capture(args.name), out, separators=(",", ":"))
            out.write("\n")
    report(args.name, Path.cwd() if args.run else args.data_dir)
