"""Compare matched allocation and instruction slopes per complete RPC."""
from collections import defaultdict
import json
from pathlib import Path
from statistics import median

METHODS = ("unary", "download", "upload", "bidi")
ROLES = ("base", "shared")


def read(path):
    return [json.loads(s) for s in Path(path).read_text().splitlines()]


for sample, metrics, widths, n, repeats in (
    ("count", ("alloc", "alloc_bytes"), (54, 1024), 512, 5),
    ("cg", ("ir",), (54,), 128, 3),
):
    data = defaultdict(dict)
    for row in read(sample + ".jsonl"):
        key = row["op"], row["width"], row["role"], row["repetition"]
        assert row["calls"] not in data[key]
        data[key][row["calls"]] = row
    for op in METHODS:
        for width in widths:
            observed = {}
            for role in ROLES:
                pairs = [data[op, width, role, rep] for rep in range(repeats)]
                assert all(set(pair) == {40, n + 8} for pair in pairs)
                values = {row["future"] for pair in pairs for row in pair.values()}
                assert len(values) == 1
                observed[role] = dict(future=values.pop())
                for metric in metrics:
                    observed[role][metric] = median(
                        (pair[n + 8][metric] - pair[40][metric]) / (n - 32) for pair in pairs
                    )
            old, new = (observed[role] for role in ROLES)
            print(op, width, old, "->", new)
            assert new["future"] <= old["future"]
            if sample == "count":
                assert new["alloc"] <= old["alloc"] * .98
                assert new["alloc_bytes"] <= old["alloc_bytes"]
            else:
                assert new["ir"] <= old["ir"] * 1.02

expected = {(op, width, role) for op in METHODS for width in (54, 1024) for role in ROLES}
checks = read("check-104.jsonl")
assert len(checks) == len(expected)
assert {(r["op"], r["width"], r["role"]) for r in checks if r["stack_size"] == 106496} == expected
baseline = read("base-layout.jsonl")
candidate = read("shared-layout.jsonl")
assert [r["bytes"] for r in baseline] == [0, 512, 1024, 4096, 16384]
for a, b in zip(baseline, candidate, strict=True):
    assert a["bytes"] == b["bytes"]
    assert all(b[op] <= a[op] for op in METHODS)
assert len(read("base-check.jsonl")) == 8
before, after = read("idle.jsonl")
assert before["role"] == "base" and before["exit_status"] == 0 and not before["exited_while_idle"]
assert after["role"] == "shared" and after["stack_size"] == before["stack_size"] == 102400
if after["overflow"] and after["exited_while_idle"]:
    print("HOLD: stack overflow at TCP accept before any RPC on the 100 KiB worker.")
else:
    print("The original overflow was not reproduced. Recheck all 100 KiB controls before adoption.")
