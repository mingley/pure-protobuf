"""Validate output bytes, paired costs and timing controls. Use --csv for every cell."""
from argparse import ArgumentParser
import csv
from itertools import permutations
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

if not __debug__:
    raise SystemExit("Run without -O or PYTHONOPTIMIZE")
here = Path(__file__).resolve().parent
lib = run_path(str(here.parent / "reflection-json-names/results.py"))
load, stats = lib["shared"]["load"], lib["stats"]
cli = ArgumentParser(description=__doc__)
cli.add_argument("folder", type=Path, default=here, nargs="?")
cli.add_argument("--csv", action="store_true")
args = cli.parse_args()
data, again = (load(args.folder / f"{name}.json.gz") for name in ("data", "recheck"))
assert data["sources"] == ["d42169f4647127eea87e0ec180610470aba4e222",
                           "6072cbd336046387f2b99624c5a7b685e3834e75"]
assert data["binaries"] == again["binaries"]
trial, = data["trials"]
assert trial["cpu"] == again["cpu"]
native = data["outcomes"]["before"]
assert native == data["outcomes"]["after"] and len(native) == 89
valid = {k for k, v in native.items() if v == data["outcomes"]["peer"][k] != "err"}
assert len(valid) == 76 and valid == set(trial["reads"]["peer"])
writer = csv.writer(sys.stdout, lineterminator="\n")
if args.csv:
    writer.writerow("stage case arm CPU_ns wall_ns p50_ns p99_ns Ir requests bytes".split())

for stage in ("reads", "lookup"):
    keys = set(native) | {"parse." + k for k in native} if stage == "reads" else set(lib["LOOKUPS"])
    for arm in ("before", "after"):
        assert set(trial[stage][arm]) == keys
    for run, third in ((trial, "peer"), (again, "again")):
        for block, order in zip(run["blocks"], permutations(("before", "after", third)), strict=True):
            assert list(block[stage]) == [a for a in order if a in trial[stage] or a == "again"]
            for arm, samples in block[stage].items():
                assert samples.keys() == trial[stage]["before" if arm == "again" else arm].keys()
                assert all(min(r) > 0 and r[-1] >= r[-2] for r in samples.values())
    for key in sorted(keys):
        base, head = (stats(trial, stage, arm, key) for arm in ("before", "after"))
        assert head[4] <= base[4] * 1.01 and head[5] <= base[5] and head[6] <= base[6], key
        if key == "many":
            assert head[4] <= base[4] * 0.98 and head[5] == 22 < base[5] == 39
        if args.csv:
            for arm in trial[stage]:
                if key in trial[stage][arm]:
                    writer.writerow([stage, key, arm, *stats(trial, stage, arm, key)])
        elif key in {"many", "empty", "json", "nested", "escaped-16-asc", "skip-object-last"}:
            print(key, "CPU / wall / p50 / p99 / instructions / requests / bytes")
            for arm in trial[stage]:
                print(arm, stats(trial, stage, arm, key))
            for label, idx in (("CPU", 1), ("p50", -2), ("p99", -1)):
                for role in ("again", "after"):
                    ratios = [b[stage][role][key][idx] / b[stage]["before"][key][idx]
                              for b in again["blocks"]]
                    print(label, role, f"{median(ratios) - 1:+.2%}")

# The focused triplets use two runs of the same retained binary. Their
# differences show how much of the measured change can be timing noise.
controls = args.folder / "controls.json.gz"
if controls.exists():
    control = load(controls)
    assert control["binaries"] == [data["binaries"][arm + "/clocked"] for arm in ("before", "after")]
    blocks = control["blocks"]
    cases = blocks[0]["before"].keys()
    assert len(cases) == 36 and cases <= set(trial["reads"]["before"])
    orders = list(permutations(("before", "after", "again"))) * 3
    for block, order in zip(blocks, orders, strict=True):
        assert tuple(block) == order
        for samples in block.values():
            assert samples.keys() == cases
            assert all(min(r) > 0 and r[-1] >= r[-2] for r in samples.values())
        assert all(len({samples[k][0] for samples in block.values()}) == 1 for k in cases)
    if not args.csv:
        for key in ("many", "FieldNameEscaped", "parse.FieldNameEscaped", "parse.one"):
            for label, idx in (("CPU", 1), ("p50", -2), ("p99", -1)):
                for role in ("again", "after"):
                    ratios = [b[role][key][idx] / b["before"][key][idx] for b in blocks]
                    print("focused", key, label, role, f"{median(ratios) - 1:+.2%}")
