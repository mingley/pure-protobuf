#!/usr/bin/env bash
set -euo pipefail
: "${LOCK:?benchmark lock path}"
: "${CARGO_TARGET_DIR:?build directory}"
here=$(cd "$(dirname "$0")" && pwd)
target="${2:-$CARGO_TARGET_DIR/release}"
flags=(-L "dependency=$target/deps")
for x in "$target"/build/*/*/out; do flags+=(-L "dependency=$x"); done
rlib=$(find "$target" -name 'libpbrs-*.rlib' -printf '%T@ %p\n'|sort -rn|head -1|cut -d' ' -f2)
if [[ -n ${3:-} ]]; then rlib=$3; fi
flock -s "$LOCK" rustc --edition=2024 --extern "pbrs=$rlib" "${flags[@]}" "$here/size.rs" -o "$1"
flock -s "$LOCK" "$1"
