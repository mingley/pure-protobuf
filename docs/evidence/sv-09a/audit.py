"""Compute matched per-RPC costs, preserving all runs for inspection."""
import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

samples = defaultdict(lambda: defaultdict(dict))
for filename in sys.argv[1:]:
    for line in Path(filename).read_text().splitlines():
        row = json.loads(line)
        key = row["mode"], row["op"], row["width"]
        pair = row["role"], row["repetition"]
        assert row["calls"] not in samples[key][pair]
        samples[key][pair][row["calls"]] = row

for key, rows in sorted(samples.items()):
    by_role = defaultdict(lambda: defaultdict(list))
    for (role, repeat), runs in sorted(rows.items()):
        data = by_role[role]
        for row in runs.values():
            for metric in ("future", "stack_bytes", "s_cpu", "c_cpu", "rps", "p50", "p99"):
                if metric in row:
                    data[metric].append(row[metric])
        for metric in ("alloc", "alloc_bytes", "ir"):
            if metric in row:
                n, m = sorted(runs)
                data[metric].append((runs[m][metric] - runs[n][metric]) / (m - n))
    print(*key)
    for role, data in sorted(by_role.items()):
        print(" ", role, end="")
        for metric, values in data.items():
            print(" ", metric, round(statistics.median(values), 3), end="")
            if len(set(values)) > 1:
                print(f" [{min(values):.2f}..{max(values):.2f}]", end="")
        print()
    if key[0] in ("count", "cg"):
        med = {role: {metric: statistics.median(vals) for metric, vals in data.items()}
               for role, data in by_role.items()}
        before, after = med["base"], med["compact"]
        assert after["future"] <= before["future"], f"larger boxed future: {key}"
        for metric in before.keys() - {"future"}:
            assert after[metric] <= before[metric] * 1.02, f"RPC regression: {key} {metric}"
        if key[0] == "count" and key[1] in ("bidi", "upload"):
            assert after["alloc"] <= before["alloc"] * 0.98, f"allocation target missed: {key}"
