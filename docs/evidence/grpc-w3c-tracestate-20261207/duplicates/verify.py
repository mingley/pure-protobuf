"""Check the recorded official Python, public Rust, real RPC and heap rows."""
import json
from pathlib import Path
from replay import CASES, expected_native

here = Path(__file__).resolve().parent
for arm in ("before", "after"):
    baseline = arm == "before"
    result = json.loads((here / f"{arm}.json").read_text())
    official = {r["case"]: r for r in result["official"]}
    native = {(r["mode"], r["case"]): r for r in result["native"]}
    wire = {r["case"]: r for r in result["tcp"]}
    assert len(result["official"]) == len(official) == len(CASES)
    assert len(result["tcp"]) == len(wire) == len(CASES)
    assert len(result["native"]) == len(native) == 2 * len(CASES) + 1
    for name, fields in CASES.items():
        extracted = expected_native(name, fields, baseline)
        app = expected_native(name, fields, baseline, direct=True)
        assert native["extract", name]["state"] == extracted
        assert native["extract", name]["emit"] == (extracted or "<absent>")
        assert native["direct", name]["state"] == ",".join(fields)
        assert native["direct", name]["emit"] == (app or "<absent>")
        assert wire[name]["parent_state"] == extracted
        assert wire[name]["received"] == fields
        expected_py = ",".join(fields) if name in ("unique", "full_key", "at_32_unique") else None
        assert official[name]["state"] == expected_py and official[name]["valid_parent"]
    assert native["direct", "digit_initial"]["emit"] == "7vendor=value"
    heap = [list(map(int, line.split())) for line in (here / f"heap-{arm}.tsv").read_text().splitlines()]
    assert [row[0] for row in heap] == [0, 1, 3, 16, 32] and all(row[1] == 256 for row in heap)
    expected = (
        [(4, 150), (10, 239), (16, 419), (55, 1613), (103, 3117)]
        if baseline else [(1, 55), (4, 92), (6, 168), (19, 674), (35, 1314)]
    )
    for (_, iterations, calls, size), (per_call, per_size) in zip(heap, expected, strict=True):
        assert (calls, size) == (iterations * per_call, iterations * per_size)
    print(f"{arm}: {len(official)} Python, {len(native)} propagator, {len(wire)} RPC and {len(heap)} allocation cases")
