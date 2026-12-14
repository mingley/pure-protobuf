#!/usr/bin/env bash
# Build the same full consumer as PK-18r.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
bash "$study/../reflection-fixed-fresh/prepare.sh"
# The trial specializes grouped_fixed_len for bool in addition to six fixed-width types.
sed -i 's/for k in result) == 6/for k in result) == (7 if binary.startswith("checked") else 6)/' frames.py
