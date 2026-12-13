#!/usr/bin/env bash
# Keep the CPU, timing and allocator schedule from the field-name experiment.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cmp base.proto trial.proto
cmp base.prost.rs trial.prost.rs
bash "$here/../capture.sh" "$here/probe.py"
