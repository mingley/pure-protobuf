"""Validate per-operation allocation controls from the generated SX consumer."""
from itertools import product
from pathlib import Path
import json
import sys

modes = ("default", "empty", "reserved")
keys = list(product((False, True), ("pbrs", "prost"), modes))


def read(path):
    lines = path.read_text().splitlines()
    stats = json.loads(lines[0])
    results = {}
    for key, row in zip(keys, map(json.loads, lines[1:]), strict=True):
        assert (row.pop("shared"), row.pop("library"), row.pop("mode")) == key
        groups = row.pop("buckets_8_16_32")
        assert len(groups) == 3
        assert all(type(n) is int and n >= 0 for n in [*groups, *row.values()])
        assert row["clone"] < row["append"] <= row["kept"] <= row["live"] <= row["peak"]
        assert row["live"] - row["kept"] == (0 if key[2] == "reserved" else row["capacity"])
        assert row["after_drop"] == 0
        row["buckets_8_16_32"] = groups
        results[key] = row
    for shared, lib, mode in keys:
        assert results[shared, lib, mode] == results[not shared, lib, mode]
    return stats, results


def check(folder):
    stats, base = read(folder / "traffic-base.jsonl")
    other, trial = read(folder / "traffic-trial.jsonl")
    assert stats == other and stats["output_bytes"] == 115754
    widths = dict(stats["edited_widths"])
    assert sum(widths.values()) == 1000
    for shared in (False, True):
        for mode in modes:
            assert base[shared, "prost", mode] == trial[shared, "prost", mode]
        peer = base[shared, "prost", "empty"]
        assert (peer["calls"], peer["realloc"]) == (14, 13)
        assert base[shared, "prost", "reserved"]["calls"] == 0
        assert base[shared, "prost", "default"]["calls"] == 1
        for name, result, cutoff in (("base", base, 0), ("trial", trial, 16)):
            fresh = result[shared, "pbrs", "empty"]
            fixed = result[shared, "pbrs", "reserved"]
            assert result[shared, "pbrs", "default"] == fresh
            assert (fresh["clone"], fresh["append"]) == (312120, 336120)
            assert fresh["calls"] - fixed["calls"] == peer["calls"]
            assert fresh["requested"] - fixed["requested"] == peer["requested"]
            assert fresh["realloc"] == peer["realloc"] and fixed["realloc"] == 0
            assert fresh["kept"] == fixed["kept"] == fresh["append"] + fixed["requested"]
            buckets = [sum(n for size, n in widths.items() if size > cutoff and lo < size <= hi)
                       for lo, hi in ((0, 8), (8, 16), (16, 32))]
            assert fixed["buckets_8_16_32"] == buckets and sum(buckets) == fixed["calls"]
            assert fixed["requested"] == sum(n * width for n, width in zip(buckets, (8, 16, 32)))
            print(name, "shared" if shared else "slice", "first write", fresh["calls"],
                  "cache", fixed["calls"], fixed["requested"], "peak", fresh["peak"],
                  "retained", fresh["kept"])


if __name__ == "__main__":
    check(Path(sys.argv[1]))
