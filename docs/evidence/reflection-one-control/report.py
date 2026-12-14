"""Check PK-18p measurements and compare the four processes in each round."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from sample import CLIENTS, KEYS, SIDES, SIZES, args, orders


def time(row, i):
    return row[i] / row[1] if i in (2, 3) else row[i]


def paired(runs, key, left, right, i=2):
    return median(run[left][key][i] / run[right][key][i] for run in runs)


def blocks(runs, key, left, right):
    return [paired(runs[i:i+4], key, left, right) for i in (0, 4, 8)]


def direction(runs, key):
    comparisons = blocks(runs, key, "base", "trial") + blocks(runs, key, "repeat", "trial")
    return "slower" if max(comparisons) < 1 else "faster" if min(comparisons) > 1 else "mixed"


def validate(samples, profiles):
    expected = {f"{client}.{d}" for client in CLIENTS for d in (0, 1)}
    assert samples.keys() == profiles.keys() == expected
    for name, runs in samples.items():
        client, debug = name.split(".")
        keys = KEYS[:1] if client == "solo" else KEYS
        assert args(client, "base", debug, "time") == args(client, "repeat", debug, "time")
        for run, expected_order in zip(runs, orders(), strict=True):
            assert tuple(run) == expected_order
            for rows in run.values():
                assert tuple(rows) == keys
                for k, (size, n, cpu, elapsed, p50, p99) in rows.items():
                    assert size == SIZES[k] and n == min(60_000, max(2_000, 3_000_000 // (size + 32)))
                    assert min(cpu, elapsed, p50) > 0 and p99 >= p50
        records = profiles[name]
        assert records.keys() == {"base", "trial", "peer"}
        for side, record in records.items():
            assert set(record["costs"]) == set(keys)
            for k, (size, ir, calls, requested) in record["costs"].items():
                assert size == SIZES[k] and ir > 0 and requested >= calls >= 0
            assert record["stack"]["reflection_screen::batch"] == record["costs"]["one/reuse"][1]
            if side != "peer":
                assert record["text"] > 0 and len(record["sha256"]) == 64
                for addr, size in record["symbols"].values():
                    assert int(addr, 16) > 0 and size > 0
                if client == "solo":
                    other = profiles[f"full.{debug}"][side]
                    assert record["sha256"] == other["sha256"]
                    assert record["symbols"] == other["symbols"]


def report(samples, profiles):
    print("CPU ratios of previous/trial, repeat/trial and previous/repeat")
    print("The two identical-baseline comparisons must agree in all three blocks for a direction.")
    for name, runs in samples.items():
        p = profiles[name]
        print(name, "base and trial identical one/reuse stacks", p["base"]["stack"] == p["trial"]["stack"])
        for key in runs[0]["base"]:
            pairs = [("base", "trial"), ("repeat", "trial"), ("base", "repeat")]
            ratios = [paired(runs, key, a, b) for a, b in pairs]
            print(name, key, *(f"{r:.3f}" for r in ratios), direction(runs, key))
            if key == "one/reuse":
                for left, right in pairs:
                    values = blocks(runs, key, left, right)
                    print(" ", left + "/" + right, *(f"{r:.3f}" for r in values))
                for side in ("base", "trial"):
                    entry = p[side]
                    print(" ", side, "text", entry["text"], "encode_one", *entry["symbols"]["encode_one"],
                          "Ir/op", entry["costs"][key][1] / 256)


def emit_csv(samples, profiles):
    writer = csv.writer(sys.stdout)
    metrics = ("cpu", "elapsed", "p50", "p99")
    writer.writerow(["client", "debug", "operation", "side", "wire_bytes", "Ir_per_op",
                     "requests", "requested_bytes", *[m + "_ns" for m in metrics],
                     *[m + "_over_base" for m in metrics], *[m + "_over_trial" for m in metrics]])
    for name, runs in samples.items():
        for key in runs[0]["base"]:
            for side in SIDES:
                origin = "base" if side == "repeat" else side
                size, ir, count, total = profiles[name][origin]["costs"][key]
                absolute = [median(time(r[side][key], i) for r in runs) for i in range(2, 6)]
                ratios = [paired(runs, key, side, ref, i) for ref in ("base", "trial") for i in range(2, 6)]
                writer.writerow([*name.split("."), key, side, size, ir / 256, count, total, *absolute, *ratios])


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path(__file__).resolve().parent)
    parser.add_argument("--csv", action="store_true")
    options = parser.parse_args()
    times = json.loads(gzip.decompress((options.directory / "samples.json.gz").read_bytes()))
    costs = json.loads(gzip.decompress((options.directory / "profiles.json.gz").read_bytes()))
    validate(times, costs)
    (emit_csv if options.csv else report)(times, costs)
