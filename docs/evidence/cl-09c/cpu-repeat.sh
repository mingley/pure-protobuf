#!/usr/bin/env bash
set -euo pipefail
{
    python3 run.py time base candidate --n 4096 --rep 7 --op unary upload bidi live
    python3 run.py time base candidate --n 2048 --rep 7 --op upload bidi --messages 16
} > cpu-repeat.jsonl
python3 - <<'PY'
import statistics,json,collections
tasks=collections.defaultdict(lambda:collections.defaultdict(list))
for s in open("cpu-repeat.jsonl"):
 r=json.loads(s)
 tasks[r['op'],r['messages']][r['role']].append(r['c_cpu'])
for key,d in tasks.items():
 a,b=(d[k] for k in ['base','candidate'])
 diff=[100*(y/x-1) for x,y in zip(a,b)]
 print(key,round(statistics.median(a)),round(statistics.median(b)),round(statistics.median(diff),1),[round(f,1) for f in diff])
PY
