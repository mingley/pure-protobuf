"""Recompute paired CPU ratios. Above one means the slot-write candidate used less CPU."""
import csv
import gzip
from pathlib import Path
from statistics import median

root = Path(__file__).resolve().parent
with gzip.open(root / "all-samples.csv.gz", "rt") as file:
    rows = list(csv.DictReader(file))


def ratio(group, first, second):
    def times(arm):
        return {r["block"]: int(r["cpu_ns"]) / int(r["iterations"])
                for r in group if r["arm"] == arm}
    reference = times(first)
    candidate = times(second)
    assert set(reference) == set(candidate) and reference
    return [reference[k] / candidate[k] for k in sorted(reference, key=int)]


def describe(values):
    return f"{median(values):.3f}x, {sum(v > 1 for v in values)}/{len(values)} wins"


for label, pairs in [("output", ((0, 1), (3, 2))), ("output-second", ((1, 0), (2, 3)))]:
    capture = [r for r in rows if r["capture"] == label]
    for stage in ("new_empty", "new_scalars", "parse_empty", "parse_id", "parse_ts", "parse_full"):
        stage_rows = [r for r in capture if r["experiment"] == "lifecycle" and r["fixture"] == stage]
        assert len(stage_rows) == 64
        results = []
        for base_process, candidate_process in pairs:
            pair = [r for r in stage_rows if (r["arm"], int(r["process"])) in
                    (("baseline", base_process), ("candidate", candidate_process))]
            results.append(describe(ratio(pair, "baseline", "candidate")))
        print(label, stage, *results, sep=", ")
    typed = [r for r in capture if r["experiment"] == "typed full"]
    assert len(typed) == 24
    print(label, "full parse with six getters", describe(ratio(typed, "baseline", "candidate")),
          "C++ CPU / candidate", describe(ratio(typed, "cpp", "candidate")), sep=", ")
    for stage in ("empty", "scalars", "name", "name8", "node4"):
        clones = [r for r in capture if r["experiment"] == "clone" and r["fixture"] == stage]
        assert len(clones) == 32
        print(label, "clone", stage, describe(ratio(clones, "base", "candidate")), sep=", ")

with (root / "fixed-wide.csv").open() as file:
    fixed_rows = list(csv.DictReader(file))
for shape in ("wide_near", "wide_oneof", "sparse_high_tag"):
    group = [r for r in fixed_rows if r["shape"] == shape]
    assert len(group) == 32
    ratios = ratio(group, "base", "candidate")
    medians = [median(int(r["cpu_ns"]) / int(r["iterations"]) for r in group if r["arm"] == arm)
               for arm in ("base", "candidate")]
    print("sparse-fixed", shape, f"{medians[0]:.2f} -> {medians[1]:.2f} ns",
          describe(ratios), describe(ratios[:8]), describe(ratios[8:]),
          f"range {min(ratios):.3f}..{max(ratios):.3f}", sep=", ")
