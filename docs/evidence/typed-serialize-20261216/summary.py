"""Report the same generated operations for previous pbrs, updated pbrs and Prost."""
import json
from pathlib import Path
from runpy import run_path
from statistics import median


def measured():
    root = Path(__file__).resolve().parent
    report = run_path(str(root / "compare.py"))
    cases, orders = report["CASES"], report["ORDERS"]
    groups = {case: [] for case in cases}
    binaries = None
    for name, blocks in (("cpu", 12), ("longer", 36)):
        data = json.loads((root / (name + ".json")).read_text())
        if not (data["mode"] == "cpu" and data["blocks"] == blocks and data["cpu"] == 2
                and data["cgroup_delta"]["nr_throttled"] == 0
                and data["cases"] == list(cases) and len(data["rows"]) == blocks * len(cases)):
            raise ValueError(f"wrong timing series {name}")
        if binaries is None:
            binaries = data["binaries"]
        if data["binaries"] != binaries or set(binaries) != set(report["ARMS"]):
            raise ValueError("unmatched binaries")
        for i, (case, factor) in enumerate(cases.items()):
            rows = [row for row in data["rows"] if row["case"] == case]
            for block, row in zip(range(blocks), rows, strict=True):
                n, values = row["n"], row["values"]
                if (row["block"] != block or n != 10000 * factor or
                        tuple(values) != orders[(i + block) % len(orders)]):
                    raise ValueError("unmatched trial")
                for j, readings in enumerate(values.values()):
                    order = report["PEERS"]
                    if tuple(readings) != (order if (block + i + j) % 2 else order[::-1]):
                        raise ValueError("unexpected driver order")
                    if any(len(pair) != 2 or any(type(v) is not int or v <= 0 for v in pair)
                           for pair in readings.values()):
                        raise ValueError("invalid CPU or wall samples")
                groups[case].append((values["base"]["pbrs"][0] / n,
                                     values["candidate"]["pbrs"][0] / n,
                                     values["candidate"]["prost"][0] / n))
    return groups


if __name__ == "__main__":
    print("| Operation | Before | After | Prost | Paired CPU change | Wins vs before | Prost / after |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, group in measured().items():
        old, new, prost = map(median, zip(*group, strict=True))
        delta = median(b/a for a, b, _ in group) - 1
        ratio = median(c/b for _, b, c in group)
        wins = sum(b < a for a, b, _ in group)
        print(f"| {name} | {old:.2f} | {new:.2f} | {prost:.2f} | {delta:+.1%} "
              f"| {wins}/{len(group)} | {ratio:.3f}× |")
