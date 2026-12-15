"""Report why the earlier PK-33e prototypes were dropped."""
import json
import sys
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from compare import BUILDS, N, batch, costs, schedule
from nested import compare, load


def check_costs():
    baseline = costs(HERE.parent / "base/costs.jsonl")
    for case in ("wide", "late", "bounded", "direct"):
        candidate = costs(HERE / f"{case}.jsonl")
        worse = [key for key, values in candidate.items()
                 if any(y > 1.01 * x for x, y in zip(baseline[key], values))]
        print(case, len(worse), "over 1%")
        for key in worse:
            print(*key, baseline[key], "->", candidate[key])
    compare(load(HERE.parent / "base/nested.txt"), load(HERE / "late-nested.txt"))


def check_times():
    cases = ("s27", "s30", "s31", "s80", "u27")
    expected = ((i, c, m, o) for i, c, m, o in schedule() if c in cases and m == "slice-drop")
    rows = (HERE / "direct-timing.jsonl").read_text().splitlines()
    pairs = {case: [] for case in cases}
    for key, row in zip(expected, map(json.loads, rows), strict=True):
        label, block, case, mode, result = row
        if label not in ("initial", "reverse") or not 0 <= block < 6:
            raise ValueError(row)
        index = block + (6 if label == "reverse" else 0)
        if key != (index, case, mode, tuple(result)):
            raise ValueError(row)
        for cpu, p50, p99, size, repeats in result.values():
            if size != batch(case) or repeats != N or not 0 < p50 <= p99 or cpu <= 0:
                raise ValueError(row)
        pairs[case].append(tuple(result[k][1] / batch(case) for k in BUILDS))
    for case, times in pairs.items():
        print(case, "batch p50 ns", *(median(t) for t in zip(*times)),
              "wins", sum(b < a for a, b in times), "/", len(times))


if __name__ == "__main__":
    check_costs()
    check_times()
