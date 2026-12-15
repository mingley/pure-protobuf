"""Replay both CPU layouts or export every comparison. No compilers are needed."""
import argparse
import csv
from pathlib import Path
from runpy import run_path
from statistics import median
import sys
from types import SimpleNamespace

from capture import ARMS, WIDTHS, m
from mixed import ARMS as MIXED

HERE = Path(__file__).resolve().parent
BASE = "df6f5030587ece3ff2419f9662f86be8742e7eeb"


def trials(data):
    layouts = [["4", "1-4"], ["3", "0-3"]]
    for masks, run in zip(layouts, data["trials"], strict=True):
        assert run["cpus"] == masks and len(run["blocks"]) == 4
        for count, mask in zip((1, 4), masks):
            yield count, mask, [b[str(count)] for b in run["blocks"]]


def timed(rows, n):
    assert all(r[0] == n and min(r) > 0 and r[-2] <= r[-1] for r in rows)
    return (round(median(r[1] for r in rows) / n, 2),
            median(r[-2] for r in rows), median(r[-1] for r in rows))


def pools(data):
    assert set(data["readings"]) == {f"{s}.{v}" for v, s in ARMS}
    for version, source in ARMS:
        arm = f"{source}.{version}"
        sizes = data["readings"][arm]
        assert list(map(int, sizes)) == list(WIDTHS)
        for width, reading in sizes.items():
            stages = sorted(n for n in {2, 8, 64, int(width)} if n <= int(width))
            cost, alloc = reading["cost"], reading["alloc"]
            assert list(cost) == [f"{n}.{kind}" for n in stages
                                  for kind in ("first", "reverse", "ordered", "random")]
            assert list(alloc) == ["setup", *cost]
            for count, mask, blocks in trials(data):
                times = [b[arm][width] for b in blocks]
                assert all(list(t) == list(alloc) for t in times)
                calls, size, freed = alloc["setup"]
                held = size - freed
                assert calls > 0 and held > 0 and all(len(t["setup"]) == 1 and t["setup"][0] > 0 for t in times)
                yield (mask, count, arm, width, 0, "setup", "", calls, size, held,
                       median(t["setup"][0] for t in times), "", "")
                previous = 0
                for key, total in cost.items():
                    end, kind = key.split(".")
                    active = int(end)
                    if kind == "first":
                        n = batch = active - previous
                        previous = active
                        calls, size, freed = alloc[key]
                        held += size - freed
                        calls, size = calls / n, size / n
                    else:
                        n, batch = 16384 * count, 256
                        calls, size = alloc[key]
                        assert (calls, size) == (2, 896 if source == "peer" else 728)
                    assert min(total, calls, size, held) > 0
                    assert all(len(t[key]) == (4 if kind == "first" else 5) for t in times)
                    yield (mask, count, arm, width, active, kind, round(total / batch, 2),
                           calls, size, held, *timed([t[key] for t in times], n))


def mixed(data):
    assert set(data["cost"]) == set(MIXED)
    for _, _, blocks in trials(data):
        for b in blocks:
            assert set(b) == set(MIXED)
            assert all(set(v) == set(m.CASES) for v in b.values())
    for arm, costs in data["cost"].items():
        assert list(costs) == m.CASES
        for key, (total, calls, size) in costs.items():
            assert min(total, calls, size) > 0
            for count, mask, blocks in trials(data):
                values = [b[arm][key] for b in blocks]
                n = count * (1024 if key.startswith("words.") else 16384)
                yield (mask, count, arm, "", "", key, round(total / 256, 2), calls, size, "",
                       *timed(values, n))


def summarize(folder):
    data = m.load(folder / "pools.json.gz")
    control = m.load(folder / "mixed.json.gz")
    for version in ("earlier", "current", "tree"):
        for binary in ("clocked", "metered"):
            assert data["sha256"][f"{version}-large-{binary}"] != control["sha256"][f"{version}-{binary}"]
    rows, extra = list(pools(data)), list(mixed(control))
    print(data["cpu"], data["quota"], *data["versions"])
    for label, entry in [("Pools", data), ("Mixed inputs", control)]:
        print(label, "throttling µs", *[r["end"]["throttled_usec"] - r["start"]["throttled_usec"]
                                        for r in entry["trials"]])
    print("4,096 types. Requests at setup, retained bytes with 0 / 2 / 8 / 64 / 4,096 types read.")
    for v, s in ARMS:
        arm = f"{s}.{v}"
        warm = [r for r in rows if r[0] == "4" and r[2:4] == (arm, "4096")
                and r[5] in ("setup", "first")]
        print(f"{arm:17}", warm[0][7], *(r[9] for r in warm))
    with (folder / "layout.csv").open() as file:
        layout = {(label, int(n)): list(map(int, values)) for label, n, *values in csv.reader(file)}
    for key in ("register", "file", "peer"):
        setup = data["readings"][key + ".current"]["4096"]["alloc"]["setup"]
        assert layout[key, 1] == [setup[1] - setup[2]]
    total, fields, names, json, other = layout["maps", 1]
    assert total == fields + names + json + other
    assert layout["register", 1][0] - layout["register", 0][0] == (total - other) * 4096
    print("Single field. Number / name / JSON name maps, bytes", fields, names, json)
    print("Random FileDescriptorSet reads. Instructions / median CPU ns on CPUs 4 and 3 / p99 ns.")
    for width in WIDTHS:
        for name in ("file.earlier", "file.current", "file.tree", "peer.current"):
            a, b = [row for row in rows if row[1:6] == (1, name, str(width), width, "random")]
            print(f"{width:4} {name:13}", a[6], "/", a[10], b[10], "/", a[12], b[12])
    for mode, records in (("pools", rows), ("mixed", extra)):
        for baseline in ("earlier", "current"):
            def index(suffix):
                return {(r[0], r[1], r[2].split(".")[0] if mode == "pools" else "", *r[3:6]): r
                        for r in records if r[2].split(".")[-1] == suffix and not r[2].startswith("peer")}
            old, tree = index(baseline), index("tree")
            assert old.keys() == tree.keys()
            print(mode, "tree vs", baseline, "rows slower or larger / comparable rows")
            for i, label in enumerate(("instructions", "requests", "requested", "held", "CPU", "p50", "p99"), 6):
                pairs = [(tree[k][i], r[i]) for k, r in old.items() if r[i] != ""]
                if pairs:
                    print(label, sum(a > b for a, b in pairs), "/", len(pairs))


def controls(path):
    old = SimpleNamespace(**run_path(str(HERE.parent / "reflection-empty-read/results.py")))
    old.show(path)
    a, b = (m.load(path / side / "data.json.gz") for side in old.SIDES)
    assert (a["source"], b["source"]) == (BASE, BASE + "-tree")
    for key in old.CASES:
        assert all(a["cost"]["pbrs"][key][k] == b["cost"]["pbrs"][key][k]
                   for k in ("requests", "requested"))
    for name, extract in (("setup", old.setup), ("pool", old.pools)):
        changes = 0
        for x, y in zip(*(extract(path / side / (name + ".csv")) for side in old.SIDES), strict=True):
            assert x[0] == y[0]
            if x[-1] != y[-1]:
                print(name, *x[0], x[-1], "->", y[-1])
                changes += 1
        print(name, "changed allocation rows", changes)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("enable Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--folder", default=HERE, type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--csv", action="store_true")
    mode.add_argument("--controls", action="store_true")
    args = parser.parse_args()
    if args.csv:
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow("cpus readers arm registered active operation instructions requests bytes held cpu_ns p50_ns p99_ns".split())
        out.writerows(pools(m.load(args.folder / "pools.json.gz")))
        out.writerows(mixed(m.load(args.folder / "mixed.json.gz")))
    elif args.controls:
        controls(args.folder)
    else:
        summarize(args.folder)
