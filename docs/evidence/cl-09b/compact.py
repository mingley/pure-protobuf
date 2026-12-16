"""All three runs of an identical cell must match before recording it once."""
from collections import defaultdict
import json

data = defaultdict(lambda:defaultdict(list))
for raw in open("count.jsonl"):
    row = json.loads(raw)
    cell = tuple(row[k] for k in ("op","timeout_us","width","measured_rpc"))
    data[cell][row["role"]].append((row["alloc"], row["alloc_bytes"]))
assert len(data) == 48
for (op,t,width,n), arms in sorted(data.items()):
    result = dict(op=op,timeout_us=t,width=width,n=n,repeat=3)
    for role in ("base","candidate"):
        runs=arms[role]
        assert len(runs)==3 and len(set(runs))==1, (result, role,runs)
        result[role]=runs[0]
    print(json.dumps(result, separators=(",",":")))
