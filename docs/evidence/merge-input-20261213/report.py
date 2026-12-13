"""Replay CPU ratios and nearest-rank latency from the two captures."""
from collections import Counter, defaultdict
import gzip
import json
from math import ceil
from statistics import median

from capture import (BLOCKS, CLOCKS, COPY_MODES, COPY_WRITES, LINKS, N, SEEDS,
                     cases_for, key, select_modes)


def load(name, iters, modes):
    with gzip.open(name + ".json.gz") as f:
        data = json.load(f)
    if data["iters"] != iters or data["rows"].keys() != {key(c) for c in cases_for(modes) + CLOCKS}:
        raise ValueError("unexpected iterations or cases")
    hashes = data["sha256"]
    if (hashes.keys() != {f"{link}.{kind}" for link in LINKS for kind in ("time", "alloc")}
            or len(set(hashes.values())) != 4):
        raise ValueError("expected separate allocator and timing links")
    for case in cases_for(modes) + CLOCKS:
        row = data["rows"][key(case)]
        if len(row["latency"]) != BLOCKS or len(row["times"]) != (0 if case in CLOCKS else BLOCKS):
            raise ValueError(f"incomplete capture for {case}")
        for block in row["latency"]:
            if (sum(count for _, count in block) != N or len(dict(block)) != len(block)
                    or any(ns < 0 or count < 1 for ns, count in block)):
                raise ValueError(f"invalid latency block for {case}")
        if any(min(cpu, wall) <= 0 for cpu, wall in row["times"]):
            raise ValueError(f"invalid timing for {case}")
    print(name, "CPU", data["cpu"], "iterations", iters,
          "throttles", data["cgroup_delta"].get("nr_throttled", "unknown"))
    return data


def tails(row):
    counts = Counter()
    for block in row["latency"]:
        counts.update(dict(block))
    result = []
    for p in (50, 99):
        remaining = ceil(N * BLOCKS * p / 100)
        for ns, count in sorted(counts.items()):
            remaining -= count
            if remaining <= 0:
                result.append(ns)
                break
    return result


def summarize(data, baseline, ratios, modes):
    print("link/seed/peer/operation  cpu_ns wall_ns  p50 p99   Ir calls bytes")
    rows = data["rows"]
    for c in cases_for(modes) + CLOCKS:
        row = rows[key(c)]
        if c in CLOCKS:
            print(key(c), "timer", *tails(row))
            continue
        counts = baseline["rows"][key(c)]
        lo, hi = counts["ir"]
        allocs = [counts[m] / 2000 for m in ("calls", "bytes")]
        if not 0 < lo < hi or min(allocs) < 0:
            raise ValueError(f"invalid counters for {c}")
        ns = [median(samples) / data["iters"] for samples in zip(*row["times"])]
        print(f"{key(c):28}", *(f"{v:6.2f}" for v in ns), *tails(row),
              f"{(hi-lo)/500:6.1f}", *allocs)

    def paired(label, left, right):
        a, b = [rows[key((link, seed, *spec))]["times"] for spec in (left, right)]
        pair = [median(x[i] / y[i] for x, y in zip(a, b, strict=True)) for i in (0, 1)]
        ratios[label].append(pair)
        print(link, seed, label, *(f"{x:.4f}" for x in pair))

    print("link seed comparison CPU ratio, elapsed ratio")
    for link in LINKS:
        for seed in SEEDS:
            for mode in modes:
                paired("Prost/pbrs " + mode, ("prost", mode), ("pbrs", mode))
            if modes == COPY_MODES:
                for peer in ("pbrs", "prost"):
                    for op in COPY_WRITES:
                        paired(peer + " " + op + "/ref", (peer, op), (peer, op + "ref"))
                    paired(peer + " copy/read", (peer, "copy"), (peer, "read"))
                paired("pbrs encode/typed", ("pbrs", "encode"), ("pbrs", "typed"))
            else:
                for peer in ("pbrs", "prost"):
                    for mode in ("split", "relay"):
                        paired(peer + " fresh/" + mode, (peer, "fresh"), (peer, mode))
                paired("pbrs fresh/typed", ("pbrs", "fresh"), ("pbrs", "typed"))


if __name__ == "__main__":
    modes = select_modes()
    short = load("short", 500_000, modes)
    long = load("long", 2_000_000, modes)
    if short["cpu"] == long["cpu"] or short["sha256"] != long["sha256"]:
        raise ValueError("expected the same executables on two CPUs")
    ratios = defaultdict(list)
    for capture in (short, long):
        summarize(capture, short, ratios, modes)
    print("Ranges of 12 paired medians per comparison, first CPU then elapsed")
    for label, pairs in ratios.items():
        print(f"{label:22}", *(f"{min(v):.3f}-{max(v):.3f}" for v in zip(*pairs)))
