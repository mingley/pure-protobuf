"""Generated scalar and packed comparisons, sharing the existing PK-32 consumer."""
import argparse
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-scalar-copy-20261212"))
import measure

compare = measure.compare
# The number is a width for scalar and batch, and a count for the other cases.
compare.CASES[:] = [(op, width) for op in ("scalar", "batch") for width in range(1, 11)]
compare.CASES.extend((op, count) for op in ("negative", "emit", "cached", "warm", "first")
                     for count in (1, 64, 256))
compare.CASES.extend([("negative", 16), ("negative", 17), ("nine", 64),
                      ("widths", 256), ("edge", 64), ("short", 17), ("double", 256),
                      ("roundtrip", 64), ("edit", 64), ("read", 64), ("tags", 16)])
measure.TARGETS = {("scalar", 10), ("batch", 10), ("negative", 64), ("negative", 256)}


def read_or_capture(path, fresh, capture, *args):
    if not fresh:
        return json.loads(path.read_text())
    with path.open("x") as output:
        data = capture(*args)
        json.dump(data, output, separators=(",", ":"))
        output.write("\n")
    return data


def check_hashes(data, peers):
    binaries = data["binaries"]
    expected = {f"{p}.{mode}" for p in peers if p != "prost" for mode in ("cpu", "alloc")}
    if binaries.keys() != expected or any(
            not re.fullmatch("[a-f0-9]{64}", h) for h in binaries.values()):
        raise ValueError("missing or invalid binary fingerprints")


def run(which, fresh):
    directory = Path.cwd() if fresh else HERE
    path = directory / (which + ".json")
    if which == "sweep":
        # Import separately because this older script has its own case list.
        sys.path.insert(0, str(HERE.parent / "packed-output-20261212"))
        import sweep

        data = read_or_capture(path, fresh, sweep.capture)
        sweep.report(data)
        if any(a != b for rows in data.values() for a, b in rows):
            raise ValueError("allocation calls or bytes changed")
        return
    peers = ("base",) if which == "before" else compare.PEERS
    data = read_or_capture(path, fresh, compare.capture, peers)
    check_hashes(data, peers)
    compare.report(data, peers)
    if which == "samples":
        before = json.loads((directory / "before.json").read_text())
        check_hashes(before, ("base",))
        if not measure.compare_costs(data, before):
            raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "sweep"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    run(args.which, args.run)
