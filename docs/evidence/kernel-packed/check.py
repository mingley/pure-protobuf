"""Enforce fewer allocations for fixed payloads and no increase in mixed controls."""
from pathlib import Path
import json
import sys

from cases import fixtures

def check(work):
    cases = {name for name, _ in fixtures()}
    keys = {(name, op) for name in cases for op in ("write", "size")}
    rows = {}
    for role in ("base", "final"):
        raw = (work / f"{role}.jsonl").read_text().splitlines()
        rows[role] = {(r["case"], r["op"]): r for r in map(json.loads, raw)}
        assert len(raw) == len(keys) and set(rows[role]) == keys
    for key in sorted(keys):
        before, after = rows["base"][key], rows["final"][key]
        for what in ("requests", "bytes", "frees"):
            assert after[what] <= before[what], (key, what, before, after)
        if key[1] == "write" and key[0].startswith("f"):
            assert after["requests"] < before["requests"], key
            assert after["frees"] == 1 and after["requests"] <= 2, key
    print(f"Passed {len(cases)} allocation checks on both operations")

if __name__ == "__main__":
    check(Path(sys.argv[1]))
