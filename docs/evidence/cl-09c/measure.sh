#!/usr/bin/env bash
set -euo pipefail
{
    python3 run.py count base candidate --rep 3 --op unary download --width 54 1024
    for m in 1 4 5 16; do
        python3 run.py count base candidate --rep 3 --op upload bidi --messages "$m" --width 54 1024
    done
    python3 run.py count base candidate --rep 3 --op live --width 54 1024
    python3 run.py count base candidate --rep 3 --op live --messages 16 --width 54 1024
} > count.jsonl
{
    python3 run.py cg base candidate --n 64 --op unary download live upload bidi
    python3 run.py cg base candidate --n 64 --op upload bidi --messages 16
} > cg.jsonl
python3 run.py count base candidate --op bidi --messages 4 --width 1024 --n 32 128 --rep 11 > control.jsonl
python3 check.py > paired.jsonl
