"""Validate complete paired cells and compare per-RPC medians, no timing claims."""
import argparse
import json
from pathlib import Path
from statistics import median

p = argparse.ArgumentParser()
p.add_argument("files", nargs="+")
p.add_argument("--rep", type=int, default=3)
p.add_argument("--dispatch", nargs="+", default=["single"])
p.add_argument("--op", nargs="+", default=["unary", "burst", "tight"])
p.add_argument("--timeout-us", nargs="+", default=[0, 5000000], type=int)
p.add_argument("--mode", nargs="+", default=["cg", "count"])
args = p.parse_args()
raw = {}
for name in args.files:
    for line in Path(name).read_text().splitlines():
        row = json.loads(line)
        assert row["width"] == 1024 and row["future"] > 0
        key = tuple(row[k] for k in ("dispatch", "op", "timeout_us", "mode", "role",
                                     "repetition", "calls"))
        assert key not in raw, ("duplicate", key)
        raw[key] = row
assert len({(r["server_cpu"], r["client_cpu"], r["stack_size"]) for r in raw.values()}) == 1
failures = []
wins = []
for route in args.dispatch:
    for op in args.op:
        for cap in args.timeout_us:
            cell = route, op, cap
            sizes = {"base": set(), "candidate": set()}
            for mode in args.mode:
                fields, hi = {"cg": (("ir",), 128), "count": (("alloc", "alloc_bytes"), 512)}[mode]
                slopes = {k: {f: [] for f in fields} for k in sizes}
                for role in sizes:
                    for i in range(args.rep):
                        lo_row, hi_row = [raw.pop((*cell, mode, role, i, n + 8)) for n in (32, hi)]
                        sizes[role].update([lo_row["future"], hi_row["future"]])
                        for f in fields:
                            assert hi_row[f] > lo_row[f] > 0
                            slopes[role][f].append((hi_row[f] - lo_row[f]) / (hi - 32))
                for f in fields:
                    baseline, trial = [slopes[role][f] for role in sizes]
                    delta = median(trial) / median(baseline) - 1
                    print(json.dumps(dict(dispatch=route, op=op, timeout_us=cap, metric=f,
                                          base=baseline, candidate=trial,
                                          median_change_pct=100 * delta)))
                    if delta > 0.020000001:
                        failures.append((*cell, f))
                    elif cap and f == "ir" and delta <= -0.019999999:
                        wins.append((*cell, f))
            assert all(len(s) == 1 for s in sizes.values()), (cell, sizes)
            if max(sizes["candidate"]) > max(sizes["base"]):
                failures.append((*cell, "future"))
assert not raw, ("unexpected rows", len(raw))
qualified = (not failures and wins and args.rep >= 3 and set(args.mode) == {"cg", "count"}
             and set(args.op) == {"unary", "burst", "tight"} and set(args.timeout_us) == {0, 5000000})
print(json.dumps(dict(result="screen passed" if qualified else "hold or incomplete",
                      finite_ir_wins=wins, regressions=failures)))
