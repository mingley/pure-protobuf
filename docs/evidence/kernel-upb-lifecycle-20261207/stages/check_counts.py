"""Validate the captured allocation records at two batch sizes."""
import csv
from pathlib import Path
import sys

with Path(sys.argv[1]).open() as source:
    records = list(csv.DictReader(source))
rows = {}
for r in records:
    stage, engine = r["stage"], r["implementation"]
    n = int(r["iterations"])
    assert n in (256, 512) and (stage, engine, n) not in rows
    counts = [int(r[k]) for k in ("requests", "requested_bytes", "free_calls")]
    assert all(x > 0 and x % n == 0 for x in counts)
    rows[stage, engine, n] = tuple(x // n for x in counts)
assert len(rows) == 24
for stage in ["new_empty", "new_scalars", "parse_empty", "parse_id", "parse_ts", "parse_full"]:
    for engine in ["pbrs", "upb"]:
        a = rows[stage, engine, 256]
        assert a == rows[stage, engine, 512]
        print(stage, engine, "requests, requested bytes, frees per operation:", *a)
