"""Check complete-call client allocations against the unchanged no-timeout paths."""
import collections
import json
import statistics
import sys

cells = collections.defaultdict(dict)
for filename in sys.argv[1:]:
    with open(filename) as file:
        for line in file:
            r = json.loads(line)
            key = tuple(r[k] for k in ("mode", "op", "width", "timeout_us", "measured_rpc", "repetition"))
            assert r["role"] not in cells[key]
            cells[key][r["role"]] = r

pairs = collections.defaultdict(list)
for key, roles in sorted(cells.items()):
    a, b = roles["base"], roles["candidate"]
    if a["mode"] == "count":
        n = a["measured_rpc"]
        assert b["alloc_bytes"] <= a["alloc_bytes"], (a,b)
        if a["timeout_us"]:
            assert 100*b["alloc"] <= 98*a["alloc"], (a,b)
            assert b["alloc"] <= a["alloc"] - n, (a,b)
        else:
            assert a["alloc"] == b["alloc"] and a["alloc_bytes"] == b["alloc_bytes"], (a,b)
        pairs[key[:4]].append((a["alloc"]/n, b["alloc"]/n, (a["alloc_bytes"]-b["alloc_bytes"])/n))
    if a["mode"] == "cg":
        pairs[key[:4]].append((a["ir"]/a["calls"], b["ir"]/b["calls"]))
for key, vals in sorted(pairs.items()):
    mids = list(map(statistics.median,zip(*vals)))
    assert mids[1] <= mids[0]*1.02, (key,mids)
    print(json.dumps(dict(mode=key[0],op=key[1],width=key[2],timeout_us=key[3], pairs=len(vals), before=round(mids[0],2),after=round(mids[1],2),saved_bytes=mids[2] if key[0]=="count" else None)))
