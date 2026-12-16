"""Validate both binaries and reproduce the endpoint tables from the repo root."""
import argparse
from itertools import product
from pathlib import Path
from runpy import run_path
from statistics import median

HERE = Path(__file__).resolve().parent
PIN = "a1ee1658e206f6ec5997f416bcd3e9e9a7368f5e"
PEERS = ("native", "tonic")
SHAPES = {"unary": "Unary", "server_stream": "Four replies"}
NAMES = dict(native="pbrs", tonic="Tonic")
validator = run_path("docs/evidence/grpc-endpoints-20261214/report.py")
check = validator["check"]


def load(folder=HERE):
    reference = {}
    for name in ("plaintext", "tls"):
        records = {}
        for mode, blocks, sizes in (("timing", 4, [16384]), ("allocations", 2, [1024, 2048])):
            data, rows = validator["read"](folder / name / f"{mode}.json", mode, blocks, sizes)
            validator["check_rows"](data, name == "tls", mode == "allocations")
            check(data["source"]["commit"] == PIN, "wrong source")
            for key in ("source", "tools", "kernel", "cpu_model", "affinity", "cpu_quota_period"):
                check(reference.setdefault(key, data[key]) == data[key], f"changed {key}")
            binary = data["binary_sha256"]
            check(reference.setdefault(mode, binary) == binary, f"changed {mode} binary")
            records[mode] = rows
        check(reference["timing"] != reference["allocations"], "same binary in both modes")
        yield name, records["timing"], records["allocations"]


def cells(timing, counts):
    """Full-call medians for timing and two per-block allocation slopes."""
    for shape, client, server in product(SHAPES, PEERS, PEERS):
        key = shape, client, server
        runs = [timing[b, *key, 16384] for b in range(1, 5)]
        costs = {}
        for field, factor in (("qps", 1), ("p50_ns", .001), ("p99_ns", .001),
                              ("client_cpu_s", 1e6 / 16384), ("server_cpu_s", 1e6 / 16384)):
            costs[field] = median(r[field] for r in runs) * factor
        for side, metric in product(("client", "server"), ("allocations", "requested_bytes")):
            def value(b, n):
                return counts[b, *key, n]["allocations"][side][metric]
            costs[f"{side}_{metric}"] = median((value(b, 2048) - value(b, 1024)) / 1024 for b in (1, 2))
        yield key, costs


def swaps(timing):
    for shape, changed, fixed in product(SHAPES, ("client", "server"), PEERS):
        results = []
        for block in range(1, 5):
            clients = PEERS if changed == "client" else (fixed, fixed)
            servers = PEERS if changed == "server" else (fixed, fixed)
            a, b = (timing[block, shape, c, s, 16384] for c, s in zip(clients, servers, strict=True))
            results.append((a["qps"] / b["qps"], b["p50_ns"] / a["p50_ns"],
                            b["p99_ns"] / a["p99_ns"], b[f"{changed}_cpu_s"] / a[f"{changed}_cpu_s"]))
        yield (shape, changed, fixed), list(zip(*results))


def tables(folder=HERE):
    for mode, timing, counts in load(folder):
        print(f"## {'TLS' if mode == 'tls' else 'Plaintext'}\n")
        print(f"[Timing]({mode}/timing.json) · [Allocation totals]({mode}/allocations.json)\n")
        print("| RPC | Client → server | RPC/s | p50 µs | p99 µs | CPU µs | Allocations | Bytes |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
        for (shape, c, s), v in cells(timing, counts):
            print(f"| {SHAPES[shape]} | {NAMES[c]} → {NAMES[s]} | {v['qps']:,.0f} | "
                  f"{v['p50_ns']:.0f} | {v['p99_ns']:.0f} | "
                  f"{v['client_cpu_s']:.1f} / {v['server_cpu_s']:.1f} | "
                  f"{v['client_allocations']:.1f} / {v['server_allocations']:.1f} | "
                  f"{v['client_requested_bytes']:,.0f} / {v['server_requested_bytes']:,.0f} |")
        print("\n| RPC | Change | Fixed peer | RPC/s ratio [range] | p50 ratio | p99 ratio | CPU ratio |")
        print("| --- | --- | --- | ---: | ---: | ---: | ---: |")
        for (shape, side, fixed), (q, p50, p99, cpu) in swaps(timing):
            print(f"| {SHAPES[shape]} | {side} | {NAMES[fixed]} | "
                  f"{median(q):.2f} [{min(q):.2f}–{max(q):.2f}] | {median(p50):.2f} | "
                  f"{median(p99):.2f} | {median(cpu):.2f} |")
        print()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, nargs="?", default=HERE)
    tables(parser.parse_args().folder)
