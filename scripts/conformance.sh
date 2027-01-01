#!/usr/bin/env bash
# Build official conformance_test_runner from the vendored pin and run it
# against native messages or a rust_out mode (required ×2, then recommended).
# Uses cmake's protoc from that same build; does not require system protoc.
set -euo pipefail
TESTEE=native
KERNEL=default
while (( $# )); do
  if [[ $1 == --fixed-kernel ]]; then
    KERNEL=fixed
    shift
  elif [[ $1 == --testee && ${2:-} =~ ^(native|rust-out|rust-out-registered|rust-out-embedded|rust-out-formats)$ ]]; then
    TESTEE="$2"
    shift 2
  else
    echo 'usage: scripts/conformance.sh [--testee native|rust-out|rust-out-registered|rust-out-embedded|rust-out-formats] [--fixed-kernel]' >&2
    exit 2
  fi
done
if [[ $TESTEE == native && $KERNEL == fixed ]]; then
  echo '--fixed-kernel needs a rust-out testee' >&2
  exit 2
fi
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
MANIFEST="$ROOT/Cargo.toml"
TARGET=conformance
DEFAULT_OUT="$ROOT/target/conformance-out"
CARGO_ARGS=(--release)
if [[ $TESTEE != native ]]; then
  MANIFEST="$ROOT/tests/rust_out_conformance/Cargo.toml"
  TARGET=conformance-rust-out
  DEFAULT_OUT="$ROOT/target/conformance-$TESTEE"
  CARGO_ARGS=(--locked)
  case "$TESTEE" in
    rust-out-registered) CARGO_ARGS+=(--features registered-extensions) ;;
    rust-out-embedded) CARGO_ARGS+=(--features embedded-extensions) ;;
    rust-out-formats) CARGO_ARGS+=(--features formats) ;;
  esac
  if [[ $KERNEL == fixed ]]; then
    CARGO_ARGS+=(--features fixed-kernel)
    DEFAULT_OUT+=-fixed
  fi
fi
OUT="${CONFORMANCE_OUTPUT_DIR:-$DEFAULT_OUT}"
OUT_REQ1="$OUT/required_1"
OUT_REQ2="$OUT/required_2"
OUT_REC="$OUT/recommended"
mkdir -p "$OUT" "$OUT_REQ1" "$OUT_REQ2" "$OUT_REC"
# Only qualification evidence from this invocation can feed its summary.
rm -f -- "$OUT/summary.json" "$OUT_REQ1/runner.log" "$OUT_REQ2/runner.log" "$OUT_REC/runner.log"
PIN="$(cat "$ROOT/vendor/google/PIN")"
SHA="$(cat "$ROOT/vendor/google/SHA")"

GIT_COMMIT="$(git rev-parse HEAD 2>/dev/null || echo "${GITHUB_SHA:-unknown}")"
GIT_DIRTY=0
if ! git diff --quiet HEAD --; then
  GIT_DIRTY=1
fi
TIMESTAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
EDITION="2023"

write_summary() {
  python3 "$ROOT/scripts/conformance-report.py" \
    "$OUT" "$PIN" "$SHA" "$GIT_COMMIT" "$TIMESTAMP" "$EDITION" "$GIT_DIRTY" --testee "$TESTEE" --kernel "$KERNEL"
}

trap 'write_summary || echo "::error::$TESTEE conformance failed or incomplete" >&2' EXIT

# Cargo configuration can change both the target directory and the target triple.
./scripts/fetch-protobuf.sh
BUILD="$ROOT/target/conformance-build"
RUNNER="$BUILD/conformance_test_runner"
PROTOC="$BUILD/protoc"
STAMP="$BUILD/.pbrs-protobuf-pin"
EXPECTED_STAMP="$PIN $SHA"
if [[ ! -x "$RUNNER" || ! -x "$PROTOC" || ! -f "$STAMP" || "$(cat "$STAMP")" != "$EXPECTED_STAMP" ]]; then
  cmake -S third_party/protobuf -B "$BUILD" \
    -Dprotobuf_BUILD_CONFORMANCE=ON \
    -Dprotobuf_BUILD_TESTS=OFF
  PARALLEL="${NPROC:-$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)}"
  cmake --build "$BUILD" --parallel "$PARALLEL" \
    --target conformance_test_runner --target protoc
  printf '%s\n' "$EXPECTED_STAMP" > "$STAMP"
fi
if [[ ! -x "$PROTOC" ]]; then
  echo "cmake protoc missing at $PROTOC (this path must not use system protoc)" >&2
  exit 1
fi
# cmake's protoc matches the runner pin; put it first so build.rs can
# regenerate the FDS. Vendored vendor/google/conformance_fds.bin is the
# fallback if this binary is absent at cargo-build time.
export PATH="$BUILD:$PATH"
if [[ "$(command -v protoc)" != "$PROTOC" ]]; then
  echo "expected cmake protoc $PROTOC first on PATH, got $(command -v protoc)" >&2
  exit 1
fi
echo "using cmake protoc: $PROTOC ($("$PROTOC" --version))"
# CG-14: the qualification ceiling at this pin is max-2023. The pinned
# conformance runner has no Edition 2024 cases at all, so a 2024 run would be
# case-identical to the 2023 baseline and cannot serve as 2024 evidence.
# Fail loudly if a future pin introduces 2024 cases instead of silently
# under-claiming coverage; see docs/edition-2024.md section 8.
if grep -rni "edition[_]*2024" "$ROOT/third_party/protobuf/conformance/" 2>/dev/null | grep -q .; then
  echo "pinned conformance runner gained Edition 2024 cases; revisit CG-14 2024 qualification" >&2
  exit 1
fi
echo "pinned conformance runner has no Edition 2024 cases; max-2023 remains the qualification ceiling"
BIN="$(PROTOC="$PROTOC" cargo build "${CARGO_ARGS[@]}" --manifest-path "$MANIFEST" \
  --bin "$TARGET" --message-format=json-render-diagnostics |
  python3 -c '
import json
import os
from pathlib import Path
import sys

manifest = Path(sys.argv[1]).resolve()
binary = sys.argv[2]
paths = set()
for line in sys.stdin:
    message = json.loads(line)
    target = message.get("target", {})
    if (message.get("reason") == "compiler-artifact"
            and target.get("name") == binary and target.get("kind") == ["bin"]
            and message.get("executable") and Path(message["manifest_path"]).resolve() == manifest):
        paths.add(message["executable"])
if len(paths) != 1:
    sys.exit(f"expected one conformance executable from {manifest}, got {len(paths)}")
path = paths.pop()
if not os.path.isfile(path) or not os.access(path, os.X_OK):
    sys.exit(f"Cargo conformance executable is missing or not executable: {path}")
print(path)
' "$MANIFEST" "$TARGET")"
echo "using Cargo conformance executable: $BIN"

OVERALL_FAILED=0

run_pass() {
  local title="$1"
  local out_sub="$2"
  shift 2
  local log_file="$out_sub/runner.log"
  mkdir -p "$out_sub"
  echo "===== $title ====="
  local exit_code=0
  "$@" 2>&1 | tee "$log_file" || exit_code=$?
  if [[ $exit_code -ne 0 ]]; then
    echo "FAIL: $title failed with exit code $exit_code" >&2
    OVERALL_FAILED=1
    return $exit_code
  fi
}

run_pass "required run 1" "$OUT_REQ1" "$RUNNER" --maximum_edition 2023 --output_dir "$OUT_REQ1" "$BIN" || true
if [[ $OVERALL_FAILED -eq 0 ]]; then
  run_pass "required run 2" "$OUT_REQ2" "$RUNNER" --maximum_edition 2023 --output_dir "$OUT_REQ2" "$BIN" || true
fi
if [[ $OVERALL_FAILED -eq 0 ]]; then
  run_pass "recommended" "$OUT_REC" "$RUNNER" --enforce_recommended --maximum_edition 2023 --output_dir "$OUT_REC" "$BIN" || true
fi

if [[ $OVERALL_FAILED -ne 0 ]]; then
  echo "FAIL: conformance qualification failed" >&2
  exit 1
fi

trap - EXIT
if ! write_summary; then
  echo "FAIL: binary/JSON or text conformance evidence missing or inconsistent" >&2
  exit 1
fi
echo "PASS: all conformance passes completed successfully"
