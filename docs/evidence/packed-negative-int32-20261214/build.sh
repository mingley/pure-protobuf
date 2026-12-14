#!/usr/bin/env bash
# Keep the two consumers and all Cargo settings identical to PK-04as.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
previous="$here/../packed-int32-write-20261214/build.sh"
base=562ae6bbb281221d214a0b324d61c5cf86b78cb3
sed "s/^base=.*/base=$base/" "$previous" > compile.sh
bash -c 'source compile.sh' "$previous" "$@"
git -C "$here" show "$base:Cargo.lock" | cmp - src/Cargo.lock
