#!/usr/bin/env bash
# Run from a clean, disposable repository worktree for either build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
testfile=src/packed/wire_tests.rs
git diff --quiet -- "$testfile"
temp=$(mktemp -d)
cp "$testfile" "$temp/tests"
trap 'cp "$temp/tests" "$testfile"; rm -f "$temp/tests" "$temp/large.txt" "$temp/log"; rmdir "$temp"' EXIT
cat "$here/storage.rs" >>"$testfile"
: "${SX_GRPC_DIR:?set the absolute bench/grpc path}"
export LARGE_TEXT="$temp/large.txt"
protoc -I "$SX_GRPC_DIR/proto" --decode=bench.Large bench.proto <"$SX_GRPC_DIR/codec/data/large.pb" >"$LARGE_TEXT"
cargo test --locked -p pbrs --no-default-features --features std --lib report_edited_uint32_storage -- --nocapture >"$temp/log" || {
  cat "$temp/log" >&2
  exit 1
}
grep -q '1 passed' "$temp/log"
grep -E '^(shape,|[^, ]+,(true|false),)' "$temp/log"
