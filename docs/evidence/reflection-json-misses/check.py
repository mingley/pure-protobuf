"""Check the saved PK-16d costs, timings and matched outcomes."""
from itertools import permutations
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

if not __debug__:
    raise SystemExit("Run without -O")
here = Path(__file__).resolve().parent
folder = Path(sys.argv[1]) if len(sys.argv) == 2 else here
lib = run_path(str(here.parent / "reflection-json-names/results.py"))
load, stats = lib["shared"]["load"], lib["stats"]
a, b, c = (load(folder / f"{key}.json.gz") for key in ("data", "recheck", "controls"))
assert a["sources"] == ["574b01d915c824591d25639a51a794d9dba575d5",
                        "5841fc98ab4b2209751af8a2df2539fff8fb592b61e28c98c1d2f427f8452642"]
arms = ("before", "after")
assert a["binaries"] == b["binaries"]
assert c["binaries"] == [a["binaries"][arm + "/clocked"] for arm in arms]
trial, = a["trials"]
assert trial["cpu"] == b["cpu"] == c["cpu"]
out = a["outcomes"]
assert out["before"] == out["after"] and len(out["before"]) == 89
valid = {k for k, v in out["before"].items() if out["peer"][k] == v != "err"}
assert len(valid) == 76 and valid == trial["reads"]["peer"].keys()
inputs = set(out["before"])
assert len(lib["LOOKUPS"]) == 7
for op, keys in (("reads", inputs | {"parse." + k for k in inputs}), ("lookup", lib["LOOKUPS"].keys())):
    base, candidate = (trial[op][arm] for arm in arms)
    assert base.keys() == candidate.keys() == keys
    for k in keys:
        assert candidate[k][-2:] == base[k][-2:], k
        assert base[k][0] > 0 and candidate[k][0] > 0, k
    for run, third in ((trial, "peer"), (b, "again")):
        for block, order in zip(run["blocks"], permutations((*arms, third)), strict=True):
            assert tuple(block[op]) == tuple(x for x in order if x != "peer" or op == "reads")
            for role, rows in block[op].items():
                assert rows.keys() == (valid if role == "peer" else keys)
                assert all(min(v) > 0 and v[-1] >= v[-2] for v in rows.values())

assert c["directions"] == ["forward", "reverse"] * 9
selected = c["blocks"][0]["before"].keys()
assert len(selected) == 36 and selected <= trial["reads"]["before"].keys()
for block, order in zip(c["blocks"], list(permutations((*arms, "again"))) * 3, strict=True):
    assert tuple(block) == order
    for rows in block.values():
        assert rows.keys() == selected and all(min(v) > 0 and v[-1] >= v[-2] for v in rows.values())
    assert all(len({r[k][0] for r in block.values()}) == 1 for k in selected)

print("89 inputs, 76 matched reads, 89 standalone parses, seven lookup controls")
print("Added throttle events", *(t["end"]["nr_throttled"] - t["start"]["nr_throttled"]
                                  for t in (trial, b, c)))
for key in ("many", "escaped-16-desc", "one", "FieldNameEscaped", "parse.FieldNameEscaped"):
    print(key, "CPU / wall / p50 / p99 / instructions / requests / bytes")
    for arm in trial["reads"]:
        if key in trial["reads"][arm]:
            print(arm, stats(trial, "reads", arm, key))
    for label, blocks in (("all", [x["reads"] for x in b["blocks"]]), ("focused", c["blocks"])):
        for role in ("before", "again"):
            ratios = [x["after"][key][1] / x[role][key][1] for x in blocks]
            print(label, role, f"{median(ratios)-1:+.2%}", "slower", sum(x > 1 for x in ratios), "/", len(ratios))
