"""Check that the profiles cover the same warmed inputs and print Ir deltas."""
from pathlib import Path
import json
import sys

root = Path(sys.argv[1])
prior = Path("docs/evidence/sx-packed-cached-write/base.jsonl")
assert prior.read_bytes() == (root / "base.jsonl").read_bytes()


def read(name):
    return list(map(json.loads, (root / f"{name}.jsonl").read_text().splitlines()))


roles = ("base", "explicit", "direct", "mixed")
print("case width", *roles[1:])
for batch in zip(*map(read, roles), strict=True):
    case, width, base, _ = batch[0]
    assert all(row[:2] == [case, width] for row in batch)
    assert all(row[2] > 0 and (row[2] - base) % 1024 == 0 for row in batch)
    assert all(row[3] == 0 for row in batch[1:])
    print(case, width, *((row[2] - base) // 1024 for row in batch[1:]))
