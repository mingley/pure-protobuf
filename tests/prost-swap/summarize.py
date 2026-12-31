"""Prints Markdown tables from a directory written by bench.sh."""

import collections
import csv
import gzip
import pathlib
import statistics
import sys

OPS = {
    "decode": "Decode",
    "decode_read_drop": "Decode, read and drop",
    "encode": "Encode into a reused buffer",
    "encode_to_vec": "Encode to a new Vec",
    "build_encode": "Build and encode",
    "unary_decode": "Decode one message through Tonic's Streaming",
    "unary_encode": "Encode one message through Tonic's EncodeBody",
    "stream_decode": "Decode a stream of messages through Tonic's Streaming",
    "stream_encode": "Encode a stream of messages through Tonic's EncodeBody",
}


def number(value):
    if value >= 1000:
        return f"{value:,.0f}"
    return f"{value:.4g}"


def main(directory):
    directory = pathlib.Path(directory)
    times = collections.defaultdict(dict)
    size = {}
    with gzip.open(directory / "time.csv.gz", "rt") as file:
        for row in csv.DictReader(file):
            sample = (row["process"], row["block"])
            times[row["shape"], row["op"], row["arm"]][sample] = float(row["ns_per_op"])
            size[row["shape"]] = int(row["wire_bytes"])
    counts = {}
    path = directory / "instructions.csv"
    if path.exists():
        with path.open() as file:
            for row in csv.DictReader(file):
                counts[row["shape"], row["op"], row["arm"]] = int(row["instructions_per_op"])

    def ratio(shape, op, arm):
        """Returns the median and quartiles of Prost's time over `arm`'s."""
        base, other = times[shape, op, "prost"], times[shape, op, arm]
        ratios = [base[sample] / other[sample] for sample in base]
        low, middle, high = statistics.quantiles(ratios, n=4)
        return middle, low, high

    for op, title in OPS.items():
        print(f"### {title}\n")
        print("| Shape | Bytes | Prost ns | Fast ns | Speedup | Quartiles | Same-code control | Instructions |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for shape in size:
            prost = statistics.median(times[shape, op, "prost"].values())
            fast = statistics.median(times[shape, op, "fast"].values())
            middle, low, high = ratio(shape, op, "fast")
            control = ratio(shape, op, "control")[0]
            before, after = (counts.get((shape, op, arm)) for arm in ("prost", "fast"))
            work = f"{before:,} → {after:,}" if before is not None and after is not None else "—"
            print(
                f"| {shape} | {size[shape]:,} | {number(prost)} | {number(fast)} | {middle:.2f}× "
                f"| {low:.2f}–{high:.2f} | {control:.2f}× | {work} |"
            )
        print()
    slower = [
        f"{shape} · {op} ({ratio(shape, op, 'fast')[0]:.2f}×)"
        for shape in size
        for op in OPS
        if ratio(shape, op, "fast")[0] < 0.98
    ]
    print("Slower than Prost:", "; ".join(slower) or "none")
    faster_slices = [
        f"{shape} · {op} ({ratio(shape, op, 'slice')[0]:.2f}×)"
        for shape in size
        for op in ("decode", "decode_read_drop")
        if ratio(shape, op, "slice")[0] > 1.05
    ]
    print("\nProst from a slice beats Prost from Bytes:", "; ".join(faster_slices) or "none")


if __name__ == "__main__":
    main(sys.argv[1])
