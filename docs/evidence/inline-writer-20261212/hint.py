"""Screen the weaker inline hint against the same primary instruction counts."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scalar-encode-20261212"))
from stages import compare

CASES = [(op, width) for op in ("scalar", "buffer", "setbuffer") for width in range(1, 11)]


def capture():
    binary = Path("candidate.cpu")
    digest = sha256(binary.read_bytes()).hexdigest()
    rows = [[op, w, [compare.run("candidate", op, w, "ir", n) for n in (1024, 2048)]]
            for op, w in CASES]
    if digest != sha256(binary.read_bytes()).hexdigest():
        raise ValueError("hint executable changed during capture")
    return dict(binary=digest, rows=rows)


def report(data, samples):
    if not re.fullmatch("[0-9a-f]{64}", data["binary"]):
        raise ValueError("invalid binary hash")
    results = compare.verify(samples, compare.PEERS)
    print("operation bytes | current forced hint Prost Ir")
    for (op, w, (lo, hi)), case in zip(data["rows"], CASES, strict=True):
        if (op, w) != case or not 0 < lo < hi:
            raise ValueError("unexpected case or instruction count")
        base, forced, prost = [results[op, w, p][1] for p in compare.PEERS]
        print(op, w, "|", base, forced, (hi - lo) / 1024, prost)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--run", action="store_true")
    source.add_argument("--data-dir", type=Path, default=HERE)
    args = parser.parse_args()
    if args.run:
        with Path("hint.json").open("x") as out:
            json.dump(capture(), out, separators=(",", ":"))
            out.write("\n")
    else:
        report(json.loads((args.data_dir / "hint.json").read_text()),
               json.loads((args.data_dir / "samples.json").read_text()))
