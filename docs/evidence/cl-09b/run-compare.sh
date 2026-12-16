#!/usr/bin/env bash
set -euo pipefail
python3 run.py profile candidate --n 32 --op unary > candidate-profile.jsonl
bash flame.sh
for t in 0 5000000 12345678; do
  python3 run.py count base candidate --timeout-us "$t" --rep 3 --n 32 128 --width 54 1024
done > count.jsonl
python3 audit-client.py count.jsonl > summary.jsonl
for t in 0 5000000 12345678; do
  python3 run.py cg base candidate --timeout-us "$t" --n 64 --op unary
done > cg.jsonl
python3 audit-client.py count.jsonl cg.jsonl > summary.jsonl
