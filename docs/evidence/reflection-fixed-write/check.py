"""Check PK-18q evidence and report timing ratios without a Rust toolchain."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from measure import KEYS, NATIVE, PROGRAMS, orders
from report import blocks, direction, paired, time

TARGETS = ("words/reuse", "double/reuse")
GUARDS = ("one/reuse", "words-9/length", "double-9/length")
SIDES = ("current", "checked", "peer")


def read(root, name):
    return json.loads((root / (name + ".json")).read_text())


def costs(root):
    primary = {}
    for suffix, count in (("", 156), ("-reordered", 156), ("-wide", 156), ("-suffix", 30)):
        data = {side: read(root, side + suffix) for side in SIDES}
        base = data["current"]
        assert len(base) == count and all(rows.keys() == base.keys() for rows in data.values())
        for k, (size, ir, calls, total) in base.items():
            for side in SIDES:
                n, i, c, t = data[side][k]
                assert n == size and i > 0 and t >= c >= 0
                if side == "checked":
                    limit = 98 if k in TARGETS and suffix in ("", "-reordered") else 101
                    assert 100 * i <= limit * ir and c <= calls and t <= total, (suffix, k)
                if suffix == "-reordered":
                    orig = primary[side][k]
                    assert [size, c, t] == [orig[0], *orig[2:]]
        if not suffix:
            primary = data
        yield suffix, data


def check_writes(root, data):
    base = (root / "current.csv").read_bytes()
    assert base == (root / "checked.csv").read_bytes() and len(base.splitlines()) == 105
    for side in SIDES:
        keys = set()
        for line in (root / (side + ".trace")).read_text().splitlines():
            k, size, trace = line.split(maxsplit=2)
            requests = json.loads(trace)
            assert k.endswith("/fresh") and k not in keys
            keys.add(k)
            n, _, count, total = data[side][k]
            assert (int(size), len(requests), sum(requests)) == (n, count, total)
        assert len(keys) == 52


def validate(samples, base):
    assert set(samples) == {f"{name}.{debug}" for name in PROGRAMS for debug in (0, 1)}
    for name, runs in samples.items():
        expect = set(KEYS) if name.startswith("minimal.") else set(base)
        for r, order in zip(runs, orders(), strict=True):
            assert tuple(r) == order
            for rows in r.values():
                assert rows.keys() == expect
                for k, (size, n, cpu, elapsed, p50, p99) in rows.items():
                    assert size == base[k][0]
                    count = min(60_000, max(2000, 3_000_000 // (size + 32)))
                    assert n == (1024 if k.startswith("depth-") else count)
                    assert min(cpu, elapsed, p50) > 0 and p99 >= p50


def compare(data, samples):
    for name, records in data.items():
        delta = {k: 100 * (row[1] / records["current"][k][1] - 1)
                 for k, row in records["checked"].items()}
        peak = max(delta, key=delta.get)
        print(name or "original", len(delta), "peak Ir change", peak, f"{delta[peak]:+.3f}%")
    for k in TARGETS:
        print(k, "instructions per operation", *(f"{s} {data[''][s][k][1]/256:.3f}" for s in SIDES))
    for config, runs in samples.items():
        for key in (*TARGETS, *KEYS):
            if key not in runs[0]["base"]:
                continue
            print(config, key, direction(runs, key))
            for a, b in (("base", "trial"), ("repeat", "trial"), ("base", "repeat"), ("peer", "trial")):
                ratios = [paired(runs, key, a, b, i) for i in range(2, 6)]
                print(" ", a + "/" + b, "CPU elapsed p50 p99", *(f"{v:.3f}" for v in ratios),
                      "CPU by block", *(f"{v:.3f}" for v in blocks(runs, key, a, b)))
    failures = [(name, k) for name, runs in samples.items() for k in (*TARGETS, *GUARDS)
                if k in runs[0]["base"] and direction(runs, k) == "slower"]
    print("Consistent CPU losses on targets or protected controls", failures)
    for client in ("original", "reordered"):
        builds = [samples[client + "." + d] for d in ("0", "1")]
        for op in ("fresh", "reuse", "length"):
            keys = [k for k in data[""]["current"] if k.endswith("/" + op)]
            assert len(keys) == 52
            for label in ("base", "trial"):
                misses = [k.split("/")[0] for k in keys if any(
                    paired(runs[j:j+4], k, "peer", label, i) < 3
                    for runs in builds for j in (0, 4, 8) for i in range(2, 6))]
                print(client, op, label, "3x in all blocks", 52 - len(misses), "of 52. Misses", *misses)
        losses = [k for k in data[""]["current"] if all(direction(r, k) == "slower" for r in builds)]
        print(client, "CPU losses in every block against both baselines in both builds", losses)


def export(data, samples):
    writer = csv.writer(sys.stdout)
    metrics = ("cpu", "elapsed", "p50", "p99")
    writer.writerow(["config", "operation", "side", "bytes", "Ir", "requests", "requested_bytes",
                     *[m + "_ns" for m in metrics], *[m + "_over_base" for m in metrics],
                     *[m + "_over_trial" for m in metrics]])
    for name, runs in samples.items():
        cost = data["-reordered" if name.startswith("reordered") else ""]
        for key in runs[0]["base"]:
            for side, label in NATIVE.items():
                size, ir, calls, total = cost[label][key]
                # The minimal consumer is a CPU and latency control only.
                stats = ["", "", ""] if name.startswith("minimal") else [
                    ir / (16 if key.startswith("depth-") else 256), calls, total]
                absolute = [median(time(r[side][key], i) for r in runs) for i in range(2, 6)]
                ratios = [paired(runs, key, side, ref, i) for ref in ("base", "trial") for i in range(2, 6)]
                writer.writerow([name, key, side, size, *stats, *absolute, *ratios])


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path(__file__).resolve().parent)
    parser.add_argument("--csv", action="store_true")
    options = parser.parse_args()
    folder = options.directory
    data = dict(costs(folder))
    check_writes(folder, data[""])
    runs = json.loads(gzip.decompress((folder / "samples.json.gz").read_bytes()))
    validate(runs, data[""]["current"])
    (export if options.csv else compare)(data, runs)
