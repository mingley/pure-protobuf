"""Compare complete, three-repeat SX codec runs from a single host."""
import argparse
import json
import math
from pathlib import Path
from statistics import median

SIZES = {"small": 54, "nested": 223, "numbers": 3672, "strings": 4523, "large": 114754}
REPS = ("1", "2", "3")
RUST = ("pbrs", "prost")
BOTH = RUST + ("sx", "upb", "upb-fasttable", "protobuf-cpp", "protobuf-go", "vtprotobuf")
DECODE = ("upb-alias", "upb-fasttable-alias", "vtprotobuf-unsafe")


def cells(mode):
    if mode == "packed":
        for shape in ("numbers", "large"):
            yield shape, "decode_packed", RUST
        return
    for shape in SIZES:
        yield shape, "decode", BOTH + DECODE if mode == "full" else RUST
        yield shape, "encode", BOTH if mode == "full" else RUST


def read(lines, mode):
    expected = {(shape, op, impl, rep) for shape, op, peers in cells(mode)
                for impl in peers for rep in REPS}
    samples = {}
    for line, raw in enumerate(lines, 1):
        row = json.loads(raw)
        key = tuple(row.get(k) for k in ("shape", "op", "impl", "rep"))
        if key not in expected:
            raise ValueError(f"line {line} duplicate or unexpected row {key}")
        expected.remove(key)
        ns, low, n = (row.get(k) for k in ("ns", "min_ns", "n"))
        if (row.get("bytes") != SIZES[key[0]] or type(n) is not int or n <= 0
                or not all(type(t) in (int, float) and math.isfinite(t) for t in (low, ns))
                or not 0 < low <= ns):
            raise ValueError(f"line {line} invalid sample {key}")
        samples[key] = ns
    if expected:
        raise ValueError(f"missing {len(expected)} rows including {min(expected)}")
    return samples


def compare(samples, mode):
    for shape, op, peers in cells(mode):
        values = {impl: [samples[shape, op, impl, rep] for rep in REPS] for impl in peers}
        ours = values.pop("pbrs")
        peer = min(values, key=lambda k: median(values[k]))
        # A change in the fastest peer between repeats still counts against pbrs.
        wins = sum(all(times[i] > t for times in values.values()) for i, t in enumerate(ours))
        yield shape, op, median(ours), peer, median(values[peer]), wins


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="fresh run-codec.sh JSONL output")
    parser.add_argument("--full", action="store_true", help="require all SX peers plus pbrs")
    parser.add_argument("--packed", type=Path, help="separate Rust packed read controls")
    args = parser.parse_args()
    mode = "full" if args.full else "rust"
    rows = list(compare(read(args.path.read_text().splitlines(), mode), mode))
    if args.packed:
        rows.extend(compare(read(args.packed.read_text().splitlines(), "packed"), "packed"))
    print("| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |")
    print("| --- | --- | ---: | --- | ---: | ---: | ---: |")
    for shape, op, ours, peer, theirs, wins in rows:
        precision = 3 if abs(theirs / ours - 1) < 0.005 else 2
        print(f"| {shape} | {op} | {ours:,.2f} | {peer} | {theirs:,.2f} "
              f"| {theirs / ours:.{precision}f}× | {wins}/3 |")


if __name__ == "__main__":
    main()
