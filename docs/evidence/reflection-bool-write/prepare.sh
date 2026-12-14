#!/usr/bin/env bash
# Retain the previous consumer and inspect the boolean payload writer too.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
bash "$study/../reflection-fixed-fresh/prepare.sh"
sed -i '/^        elif line.endswith("<pbrs::dynamic::DynamicMessage/i\        elif "pbrs::dynamic::write_grouped_bools" in line:\n            name = "write_grouped_bools"\n        elif "pbrs::dynamic::packed_payload" in line and "::{closure#13} " in line:\n            name = "bool_writer_0" if "bool_writer_0" not in result else "bool_writer_1"' frames.py
