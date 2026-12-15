#!/usr/bin/env bash
# Run separately from the measured binaries, against the same generated types.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${1:?pass an absolute scratch path}
role=${2:?pass base or trial}
out="$work/check-$role"
cp -R "$work/tools" "$out"
sed -i '/^        verify_children();/a\        #[cfg(feature = "allocations")] check_runs(\&nested);' "$out/probe.rs"
cat "$here/check.rs" >> "$out/probe.rs"
FLAGS=stock EXES=count RUN_DATA="$work/data" bash "$out/build.sh" "$out" > "$work/$role-check.txt"
