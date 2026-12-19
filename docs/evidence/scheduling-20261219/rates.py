"""Summarize the nine-pair loopback matrix. Run bench/tables.py for the full tables."""
import csv
from itertools import product
from pathlib import Path
from runpy import run_path
from statistics import median
import sys


def workload(shape, n):
    label = {"unary": "Unary", "server_stream": "Server", "client_stream": "Client",
             "bidi": "Ping-pong", "bidi_pipelined": "Pipelined"}[shape]
    return label if shape == "unary" else f"{label} × {n}"


def matched(path, blocks):
    with Path(path).open(newline="") as source:
        data = {}
        for row in csv.DictReader(source):
            key = (row["shape"], int(row["stream_messages"]), row["client"], row["server"],
                   int(row["repeat"]))
            if key in data or float(row["rpc_s"]) <= 0:
                raise ValueError(f"invalid sample at {key}")
            data[key] = float(row["rpc_s"])
    work = [(s, n) for s, sizes in run_path("bench/rpc.py")["SHAPES"].items() for n in sizes]
    peers = ("before", "native", "tonic")
    expected = {(s, n, c, t, b) for (s, n), c, t, b in product(work, peers, peers, range(blocks))}
    if data.keys() != expected:
        raise ValueError("expected a full nine-pair matrix")
    for shape, count in work:
        def rates(c, t):
            return [data[shape, count, c, t, b] for b in range(blocks)]

        prior, current, reference = [rates(role, role) for role in peers]
        trials = [(current, prior), (current, reference), (rates("tonic", "native"), reference),
                  (rates("native", "tonic"), reference)]
        comparisons = [[x / y for x, y in zip(a, b, strict=True)] for a, b in trials]
        yield workload(shape, count), [median(x) for x in (prior, current, reference)], comparisons


def summary(path):
    for label, rates, differences in matched(path, 6):
        delta, *ratios = [median(x) for x in differences]
        yield [label, *(f"{v:,.0f}" for v in rates), f"{(delta - 1) * 100:+.1f}%".replace("-", "−"),
               *(f"{v:.3f}×" for v in ratios)]


if __name__ == "__main__":
    table = run_path("bench/tables.py")["table"]
    table(["Work", "Before", "pbrs", "Tonic", "vs Before", "Pair", "Server", "Client"],
          summary(sys.argv[1]))
