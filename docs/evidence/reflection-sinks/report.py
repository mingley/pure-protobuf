"""Validate and summarize both captures of every output case, without a build."""
from itertools import permutations
import json
from pathlib import Path
from statistics import median
import sys

root = Path(sys.argv[1])
sides = ("base", "trial", "peer")


def read(folder, name):
    return json.loads((root / folder / (name + ".json")).read_text())


def report(name, keys, costs, runs, targets, writes=None):
    assert len(runs) == 2
    for capture in runs:
        assert [tuple(row) for row in capture] == list(permutations(sides))
        for row in capture:
            for side in sides:
                assert list(row[side]) == list(costs[side]) == keys
                for k, (length, n, cpu, wall, p50, p99) in row[side].items():
                    size, ir, calls, allocated = costs[side][k]
                    assert size == length and ir > 0 and allocated >= calls >= 0
                    assert n == min(60_000, max(2_000, 3_000_000 // (size + 32)))
                    assert cpu > 0 and wall > 0 and 0 < p50 <= p99

    print(name, "Ir delta | allocations B/T/P | CPU ns | elapsed ns | p50 ns | p99 ns",
          "| CPU B/T | CPU P/T | p50 P/T | p99 P/T")
    failed = []
    ratios = []
    for key in keys:
        base, trial, peer = (costs[s][key] for s in sides)
        assert base[0] == trial[0] == peer[0]
        if writes:
            kind, count, sink = key.split("/")
            count = int(count)
            payload = count * {"fixed32": 4, "double": 8}[kind]
            header = 2 if payload < 128 else 3
            assert trial[0] == header + payload
            for side in sides:
                u8, slices, copies, copied, staged = writes[side][key]
                assert copied == trial[0] and copies == slices + (sink == "chain")
                assert 0 <= u8 <= slices and 0 <= staged <= payload
                if side != "trial":
                    assert staged == 0
            if count >= 16 and writes["trial"][key][1] >= writes["base"][key][1]:
                failed.append(key)
        limit = 98 if key in targets else 101
        if (trial[1] * 100 > base[1] * limit or trial[2] > base[2] or trial[3] > base[3]):
            failed.append(key)

        def paired(side, col):
            return [median(block[side][key][col] / block["trial"][key][col]
                           for block in capture) for capture in runs]

        def fmt(values):
            return "/".join(f"{x:.3f}" for x in values)

        def times(col):
            def per_write(row):
                return row[col] / row[1] if col < 4 else row[col]
            return "/".join(str(round(median(per_write(r[s][key]) for r in runs[0])))
                            for s in sides)

        ratios.append([min(paired("peer", i)) for i in range(2, 6)])
        print(key, f"{trial[1] / base[1] - 1:+.2%}", "/".join(str(c[2]) for c in (base, trial, peer)),
              *(times(i) for i in range(2, 6)), fmt(paired("base", 2)),
              *(fmt(paired("peer", i)) for i in (2, 4, 5)))
    if failed:
        sys.exit(f"cost guard failed: {failed}")
    print(name, len(keys), "cost checks passed. Both captures vs peer, CPU wins",
          sum(r[0] > 1 for r in ratios), "3x CPU", sum(r[0] >= 3 for r in ratios),
          "3x CPU, elapsed, p50 and p99", sum(min(r) >= 3 for r in ratios))


keys = [f"{kind}/{n}/{sink}" for kind in ("fixed32", "double")
        for n in (1, 16, 32, 256) for sink in ("slice", "chain")]
writes = {s: read("sinks", s + "-writes") for s in sides}
print("Sink calls B/T/P: put_u8 (included in put_slice), put_slice, sink copies, sink bytes, grouped bytes")
for k in keys:
    print(k, *(writes[s][k] for s in sides))
report("sinks", keys, {s: read("sinks", s) for s in sides},
       [read("sinks", name) for name in ("runs", "repeat")],
       {k for k in keys if k.split("/")[1] != "1"}, writes)

fixed = [f"{kind}/{mode}" for kind in ("words", "double") for mode in ("fresh", "reuse")]
vector = {s: read("vector", s) for s in sides}
assert len(vector["base"]) == 28 and set(fixed) <= vector["base"].keys()
report("vector", list(vector["base"]), vector,
       [read("vector", name) for name in ("runs", "repeat")], fixed)
sizes = read("vector", "sizes")
for name in ("single", "prefix"):
    report(name, fixed, sizes[name]["costs"], sizes[name]["times"], set())
