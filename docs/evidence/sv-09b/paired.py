"""Summarize matched A/A/B triplets as percentage differences."""
import json
import math
import random
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path

groups = defaultdict(lambda: defaultdict(dict))
source = Path(sys.argv[1] if len(sys.argv) > 1 else "triplets.jsonl")
for line in source.read_text().splitlines():
    row = json.loads(line)
    group = groups[row["op"]][row["repetition"]]
    assert row["role"] not in group
    group[row["role"]] = row

rng = random.Random(902)
for method, rows in sorted(groups.items()):
    orders = Counter(tuple(group) for group in rows.values())
    assert len(orders) == 6 and len(set(orders.values())) == 1
    for metric in ("rps", "p50", "p99", "s_cpu", "c_cpu"):
        aa, ba = [], []
        for group in rows.values():
            a1, a2, b = (math.log(group[role][metric]) for role in ("base", "same", "owned"))
            aa.append(a2 - a1)
            ba.append(b - (a1 + a2) / 2)
        # Resample paired triplets, keeping the two baselines and candidate together.
        med = statistics.median
        ci = sorted(med(rng.choices(ba, k=len(ba))) for _ in range(10000))
        pct = lambda x: round(100 * math.expm1(x), 3)
        print(json.dumps(dict(
            method=method, metric=metric, pairs=len(ba),
            aa_median=pct(med(aa)), aa_median_abs_log=pct(med(map(abs, aa))),
            aa_min=pct(min(aa)), aa_max=pct(max(aa)),
            b_median=pct(med(ba)), b_lo=pct(ci[249]), b_hi=pct(ci[9749]),
            b_above=sum(x > 0 for x in ba),
        )))
