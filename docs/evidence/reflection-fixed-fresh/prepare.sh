#!/usr/bin/env bash
# Preserve the PK-18q consumers and add the fresh-vector entry point to the frame report.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
bash "$study/../reflection-fixed-write/prepare.sh"
sed -i -e '/^        elif "pbrs::dynamic::DynamicMessage".*compute_size/i\        elif line.endswith("<pbrs::dynamic::DynamicMessage as pbrs::message::Serialize>::serialize"):\n            name = "serialize"' \
    -e 's/{"compute_size",/{"serialize", "compute_size",/' frames.py
