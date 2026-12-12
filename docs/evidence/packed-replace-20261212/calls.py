"""Count allocator calls in the uninstrumented replacement binaries."""
import argparse
import hashlib
import json
from pathlib import Path
import sys
import tempfile

from measure import BATCH, CASES, LABELS

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-cache-20261212"))
from allocations import trace


def collect(tmp):
    for op, words in CASES:
        for label in LABELS:
            build, peer = ("base", "prost") if label == "prost" else (label, "pbrs")
            binary = Path(f"{build}.replace.cpu").resolve()
            # The replacement CLI takes operation, size where cycle takes size, sink.
            counts = [trace(binary, peer, op, str(words), n, tmp) for n in (8, 16)]
            yield dict(case=[op, words, label], counts=counts)


def requests(counts):
    return sum(n for key, n in counts.items() if key.startswith(("malloc.", "calloc.", "realloc.")))


def report(data):
    print("operation words build malloc+calloc+realloc per timed message")
    expected = [(op, n, label) for op, n in CASES for label in LABELS]
    for key, row in zip(expected, data["rows"], strict=True):
        if key != tuple(row["case"]):
            raise ValueError(key)
        before, after = row["counts"]
        calls = requests(after) - requests(before)
        # Each moved vector is freshly prepared outside the timer.
        timed, remainder = divmod(calls, 8 * BATCH)
        timed -= int(key[0] == "move")
        if timed < 0 or remainder:
            raise ValueError((key, calls))
        print(*key, timed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a new path")
        with tempfile.TemporaryDirectory() as tmp:
            data = dict(sha256={name: hashlib.sha256(Path(name).read_bytes()).hexdigest()
                                for name in ("base.replace.cpu", "trial.replace.cpu")},
                        rows=list(collect(Path(tmp) / "cost")))
        with args.path.open("x") as output:
            json.dump(data, output, separators=(",", ":"))
            output.write("\n")
    report(json.loads(args.path.read_text()))
