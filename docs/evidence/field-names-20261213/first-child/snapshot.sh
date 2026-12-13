#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
for link in normal shuffled; do (
    cd "$link"
    python3 -B "$here/probe.py" --snapshot "$1"
    if [[ $link == normal ]]; then bash "$here/profile.sh" "$1"; fi
); done
