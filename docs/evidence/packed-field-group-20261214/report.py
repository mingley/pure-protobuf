"""Check and inspect the generated field-6 measurements. Times are ns per operation."""
import argparse
import gzip
import json
from pathlib import Path
import re
from statistics import median

from collect import BASE, BLOCKS, CASES, PEERS, SAMPLES, cells, shapes

HERE = Path(__file__).resolve().parent
BUILDS = ("old", "new")
KEYS = {key for case in CASES for key in cells(case)}


def unique(pairs):
    d = dict(pairs)
    if len(d) != len(pairs):
        raise ValueError("duplicate key")
    return d


def load(path):
    with gzip.open(path, "rt") as f:
        data = json.load(f, object_pairs_hook=unique)
    if data["base"] != BASE:
        raise ValueError(f"wrong source for {path}")
    return data


def work(folder):
    hashes, values = {}, {}
    layouts = set()
    for name in BUILDS:
        data = load(folder / name / "work.json.gz")
        if data["rows"].keys() != KEYS:
            raise ValueError("incomplete work cases")
        hashes[name] = data["sha256"]
        if (hashes[name].keys() != {"field.time", "field.alloc"} or
                not all(re.fullmatch("[0-9a-f]{64}", v) for v in hashes[name].values())):
            raise ValueError("invalid binary identity")
        for key, ((small, large), (a, b)) in data["rows"].items():
            if not (b > a > 0 and len(small) == 2 and min(small) >= 0 and
                    large == [x * 2 for x in small]):
                raise ValueError(f"inconsistent work for {key}")
            values[name + "/" + key] = [(b-a)/500, small[0]/500, small[1]/500]
        layouts.add(data["layout"])
        print(name, data["layout"])
    if len(layouts) != 1:
        raise ValueError("mismatched message sizes")
    if hashes["old"] == hashes["new"]:
        raise ValueError("expected two builds")
    return hashes, values


def check_work(values):
    print("pbrs case/shape             Ir old/new     calls      bytes      Ir change")
    worse = []
    for key in sorted(k for k in KEYS if "/pbrs/" in k):
        before, after = (values[b + "/" + key] for b in BUILDS)
        if before != after:
            changes = [f"{x:g}/{y:g}" for x, y in zip(before, after)]
            print(f"{key.replace('/pbrs/', '/'):26} {changes[0]:13} {changes[1]:10} "
                  f"{changes[2]:11} {100*(after[0]/before[0]-1):+.2f}%")
        if any(y > 1.01*x for x, y in zip(before, after)):
            worse.append(key)
    if worse:
        raise ValueError(f"work regression above 1% in {worse}")
    print("No case exceeded the 1% work limit.")


def percentile(times, p):
    return sorted(times)[(len(times)*p + 99)//100 - 1]


def validate_samples(samples, n):
    if len(samples) != n or not all(type(x) is int and x >= 0 for x in samples):
        raise ValueError("invalid latency samples")


def read_times(folder, hashes):
    captures = []
    expected = {b + "/" + k for b in BUILDS for k in KEYS}
    for name, scale in (("paired", 1), ("long", 4)):
        data = load(folder / (name + ".json.gz"))
        rows = data["rows"]
        if data["sha256"] != hashes or data["scale"] != scale or rows.keys() != expected:
            raise ValueError("mixed binaries or unmatched timing cells")
        for key, blocks in rows.items():
            if len(blocks) != BLOCKS:
                raise ValueError("incomplete timing blocks")
            for n, cpu, wall, latency in blocks:
                if n != CASES[key.split("/")[1]]*scale or min(cpu, wall) <= 0:
                    raise ValueError(f"invalid timing row for {key}")
                validate_samples(latency, SAMPLES)
        validate_samples(data["timer"], BLOCKS*SAMPLES)
        captures.append(data)
    if captures[0]["cpu"] == captures[1]["cpu"]:
        raise ValueError("expected two different CPUs")
    return captures


def ratio(rows, lhs, rhs, clock=1):
    return median(a[clock]/b[clock] for a, b in zip(rows[lhs], rows[rhs], strict=True))


def versus_prost(rows, case, shape, build, clock=1):
    # Use the faster Prost control within each block for both pbrs builds.
    p, q = (rows[f"{b}/{case}/prost/{shape}"] for b in BUILDS)
    rust = rows[f"{build}/{case}/pbrs/{shape}"]
    return median(min(x[clock], y[clock])/z[clock] for x, y, z in zip(p, q, rust, strict=True))


def detail(captures, values, case):
    for data in captures:
        rows = data["rows"]
        print(f"\n{case}   CPU {data['cpu']}   batch CPU and elapsed medians, individual p50/p99")
        print("build peer  type     CPU     wall    p50/p99    Ir   calls  bytes")
        for key in cells(case):
            _, peer, shape = key.split("/")
            for name in BUILDS:
                k = name + "/" + key
                samples = rows[k]
                cpu, wall = (median(row[i]/row[0] for row in samples) for i in (1, 2))
                times = [v for row in samples for v in row[-1]]
                tails = f"{percentile(times, 50)}/{percentile(times, 99)}"
                ir, calls, size = values[k]
                print(f"{name:5} {peer:5} {shape:4} {cpu:7.2f} {wall:8.2f} "
                      f"{tails:>10} {ir:6g} {calls:5g} {size:6g}")
        if len(shapes(case)) == 2:
            for peer in PEERS:
                prefix = f"new/{case}/{peer}/"
                print(f"{peer}  RPC / IDs-only CPU time  {ratio(rows, prefix+'rpc', prefix+'ids'):.3f}")
        for shape in shapes(case):
            old, new = (f"{b}/{case}/pbrs/{shape}" for b in BUILDS)
            print(f"{shape}  old / new CPU  {ratio(rows, old, new):.3f}  "
                  f"old / new elapsed  {ratio(rows, old, new, 2):.3f}  "
                  f"Prost / new CPU  {versus_prost(rows, case, shape, 'new'):.3f}")


def summary(captures, show):
    for data in captures:
        a, b = (percentile(data["timer"], p) for p in (50, 99))
        print(f"CPU {data['cpu']}   timer p50/p99 {a}/{b} ns   throttle events {data['throttled']}")
    if show:
        print("Prost / pbrs by CPU, elapsed for first and second runs")
    for build in BUILDS:
        wins, losses = [], []
        for case in CASES:
            for shape in shapes(case):
                comparisons = [versus_prost(d["rows"], case, shape, build, clock)
                               for d in captures for clock in (1, 2)]
                key = f"{case}/{shape}"
                if min(comparisons) >= 3:
                    wins.append(key)
                if max(comparisons) < 1:
                    losses.append(key)
                if show:
                    print(build, key, *(f"{x:.3f}" for x in comparisons))
        print(f"{build}  {len(KEYS)//2} cases  {len(wins)} at 3x  {len(losses)} behind Prost")
        if show:
            print("At 3x", *wins)
            print("Behind", *losses)
    if show:
        print("Old / new by CPU, elapsed for first and second runs")
        for case in CASES:
            for key in cells(case):
                ratios = [ratio(d["rows"], "old/"+key, "new/"+key, clock)
                          for d in captures for clock in (1, 2)]
                print("change", key, *(f"{x:.4f}" for x in ratios))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", nargs="?", choices=list(CASES))
    parser.add_argument("--work", action="store_true", help="only compare work counts")
    parser.add_argument("--all", action="store_true", help="show every ratio in CPU, wall order")
    parser.add_argument("--results", type=Path, default=HERE)
    options = parser.parse_args()
    if options.results.resolve() == HERE / "vec":
        print("Diagnostic only. Prost copies the bytes sibling into Vec<u8>.")
    hashes, values = work(options.results)
    if not options.case or options.work:
        check_work(values)
    if not options.work:
        captures = read_times(options.results, hashes)
        summary(captures, options.all)
        if options.case:
            detail(captures, values, options.case)


if __name__ == "__main__":
    main()
