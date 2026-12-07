"""Check raw outcomes and print endpoint cost, tail and copy-site comparisons."""

from collections import Counter
import gzip
import json
from pathlib import Path

doc = json.loads(gzip.decompress(Path(__file__).with_name("samples.json.gz").read_bytes()))
for mode in ("reference", "reference-count", "reference-wire", "time", "count", "checks"):
    for cell in doc[mode]:
        m = cell["metrics"]
        assert m["offered_rpcs"] == m["dispatched_rpcs"] == m["successful_rpcs"] == cell["calls"]
        assert m["warmup_successful_rpcs"] == 8 and m["queue_overflows"] == 0
        assert m["failed_rpcs"] == 0 and m["payload_validation"] == "full-body"
        if cell["shape"] != "unary":
            assert m["first_response_samples"] == cell["calls"]
        if cell["wire"]:
            assert cell["accepts"] == len(cell["socket_bytes"]) == 1
            assert not cell["socket_errors"]
        if mode in ("time", "reference"):
            print(mode, cell["shape"], cell["variant"], round(m["throughput_qps"]),
                  round(m["e2e_latency_nanos"]["p99_nanos"]/1000), "us p99",
                  round(cell["server_ns"]/(cell["calls"]+8)/1000, 2), "us server CPU / call")
for mode in ("reference-count", "count"):
    by = {}
    for r in doc[mode]:
        by.setdefault((r["variant"], r["shim"]), {})[r["calls"]] = r
    for key, rows in by.items():
        print(key, "entries/RPC, bytes/RPC",
              *((rows[96][k]-rows[32][k])/64 for k in ("entries", "bytes")))

def groups(block, row):
    totals = Counter()
    for entry in row["hist"]:
        length, stack, count = entry[-3:]
        symbol = block["syms"][str(stack[0])] if stack else "unknown"
        totals[(length, stack[0] if stack else 0, symbol)] += count
    return totals

for kind, block in doc["release-stacks"].items():
    assert len(block["cells"]) == 12
    for r in block["cells"]:
        assert r["complete"] == r["n"] and r["qover"] == 0 and r["warm"] == 8
        assert sum(e[-1] for e in r["hist"]) == r["allocs"]
    for role in ("native", "tonic"):
        for replies in (1, 4, 16):
            small, big = sorted((r for r in block["cells"] if r["transport"] == role and
                                 r["replies"] == replies), key=lambda r: r["n"])
            print(kind, role, replies, "entries/RPC", (big["allocs"]-small["allocs"])/64,
                  "bytes/RPC", (big["bytes"]-small["bytes"])/64)
            if kind == "copy" and role == "native" and replies == 4:
                counts = groups(block, big)
                counts.subtract(groups(block, small))
                for (size, pc, sym), n in sorted(counts.items(), key=lambda item: -item[0][0]*item[1])[:8]:
                    print(hex(pc), size, n/64, sym[:100])
