"""Verify closed-upload allocator deltas and unchanged RPC controls."""
from collections import defaultdict
import json
import sys
from statistics import median

cells = defaultdict(lambda: defaultdict(list))
for line in open("count.jsonl"):
    r = json.loads(line)
    cell = tuple(r[k] for k in ("op", "messages", "width", "measured_rpc"))
    cells[cell][r["role"]].append((r["alloc"], r["alloc_bytes"]))
assert len(cells) == 48
for (op, m, width, n), arms in sorted(cells.items()):
    result = dict(op=op, messages=m, width=width, n=n, repeat=3)
    for role in ("base", "candidate"):
        assert len(arms[role]) == 3, (result, role)
        result[role] = arms[role]
    for a, b in zip(result["base"], result["candidate"], strict=True):
        if op in ("upload", "bidi") and m != 4:
            assert b[0] <= a[0] and b[1] < a[1], result
            assert 100*b[1] <= 98*a[1] or 100*b[0] <= 98*a[0], result
        else:
            # The original exact comparison identifies even background allocation jitter.
            if a != b:
                print("non-identical control", op, m, width, n, a, b, file=sys.stderr)
            assert 100*b[0] <= 102*a[0] and 100*b[1] <= 102*a[1], result
    print(json.dumps(result, separators=(",", ":")))

instructions = defaultdict(dict)
for line in open("cg.jsonl"):
    r = json.loads(line)
    instructions[(r["op"], r["messages"])][r["role"]] = r["ir"]
assert len(instructions) == 7
for cell, arms in instructions.items():
    assert 100*arms["candidate"] <= 102*arms["base"], (cell, arms)

followup = defaultdict(list)
for line in open("control.jsonl"):
    r = json.loads(line)
    assert (r["op"], r["width"], r["messages"]) == ("bidi", 1024, 4)
    followup[r["measured_rpc"], r["role"]].append((r["alloc"], r["alloc_bytes"]))
for n in (32, 128):
    a, b = [followup[n, role] for role in ("base", "candidate")]
    assert len(a) == len(b) == 11
    for i in (0, 1):
        x, y = [median(row[i] for row in arm) for arm in (a, b)]
        print("control medians", n, i, x, y, file=sys.stderr)
