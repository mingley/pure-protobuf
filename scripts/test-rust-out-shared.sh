#!/usr/bin/env bash
# Run original Google rust/test/shared integration suites in rust_out_shared.
#
# Validates the 19 official shared suites and the local recursion suite against
# the pure-protobuf (pbrs) kernel via `extern crate pbrs as protobuf` and
# `grpc_remap/protobuf-shim`.
#
# Pinned generator / runtime (derived at run time, never hardcoded):
#   - protoc pin: vendor/google/PIN @ vendor/google/SHA (v35.1 baseline)
#   - generator flags: --rust_out with --rust_opt=experimental-codegen=enabled,kernel=upb
#   - kernel runtime: pbrs version from root Cargo.toml (pure-protobuf)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

PIN_FILE="$ROOT/vendor/google/PIN"
SHA_FILE="$ROOT/vendor/google/SHA"
PIN="$(cat "$PIN_FILE" 2>/dev/null || echo "unknown")"
SHA="$(cat "$SHA_FILE" 2>/dev/null || echo "unknown")"
PBRS_VERSION="$(grep -m1 '^version = ' "$ROOT/Cargo.toml" | cut -d'"' -f2 || echo "unknown")"
REPO_SHA="$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo "unknown")"
REPO_DIRTY=""
if ! git -C "$ROOT" diff --quiet HEAD --; then
  REPO_DIRTY=" (dirty tracked worktree; not reproducible from the SHA alone)"
fi

TMP_OUT="$(mktemp)"
cleanup() {
  rm -f "$TMP_OUT"
}
trap cleanup EXIT

echo "============================================================"
echo " pure-protobuf: Original Upstream Shared Consumer Test Suite"
echo "============================================================"
echo "Upstream generator pin: $PIN ($SHA)"
PROTOC_BIN="${PROTOC:-$(command -v protoc || true)}"
if [[ -z "$PROTOC_BIN" ]] || ! command -v "$PROTOC_BIN" >/dev/null 2>&1; then
  echo "Pinned protoc not found; run ./scripts/build-pinned-protoc.sh first" >&2
  exit 1
fi
PROTOC_BIN="$(command -v "$PROTOC_BIN")"
PROTOC_BIN="$(cd "$(dirname "$PROTOC_BIN")" && pwd)/$(basename "$PROTOC_BIN")"
PROTOC_VERSION="$("$PROTOC_BIN" --version)"
if [[ "$PROTOC_VERSION" != "libprotoc ${PIN#v}" ]] ||
   [[ "$("$PROTOC_BIN" --help)" != *'--rust_out=OUT_DIR'* ]]; then
  echo "Expected protoc $PIN with built-in Rust output, got $PROTOC_VERSION ($PROTOC_BIN)" >&2
  echo "Run ./scripts/build-pinned-protoc.sh and set PROTOC to its output binary" >&2
  exit 1
fi
export PROTOC="$PROTOC_BIN"
echo "Pinned protoc:          $PROTOC_VERSION ($PROTOC)"
echo "Runtime target:         pbrs v$PBRS_VERSION (remapped as protobuf) @ $REPO_SHA$REPO_DIRTY"
echo "Generator flags:        --rust_out with --rust_opt=experimental-codegen=enabled,kernel=upb"
echo "------------------------------------------------------------"

# Verify the checkout even when cached. The matcher and both test bodies
# must be byte-identical to the same pinned Google sources.
"$ROOT/scripts/fetch-protobuf.sh"
SHARED_DIR="$ROOT/third_party/protobuf/rust/test/shared"
cmp "$ROOT/vendor/google/rust/gtest_matchers_impl.rs" "$ROOT/third_party/protobuf/rust/gtest_matchers_impl.rs"
cmp "$ROOT/vendor/google/rust-tests/shared/gtest_matchers_test.rs" "$SHARED_DIR/gtest_matchers_test.rs"
cmp "$ROOT/rust_out_shared/tests/ctype_cord_test.rs" "$SHARED_DIR/ctype_cord_test.rs"

python3 "$ROOT/scripts/shared_consumer_inventory.py" --root "$ROOT" --upstream "$SHARED_DIR"
EXPECTED_COUNT="$(python3 "$ROOT/scripts/shared_consumer_inventory.py" --count)"

# Validate grpc_remap/protobuf-shim compiles against pbrs
echo "Validating grpc_remap/protobuf-shim..."
cargo check -p protobuf --manifest-path "$ROOT/grpc_remap/Cargo.toml" --locked --quiet

# Prepare cargo test flags
CARGO_FLAGS=(--locked)
HAS_OFFLINE_OR_LOCKED=0
USER_ARGS=()

while (( $# )); do
  case "$1" in
    --) USER_ARGS+=("$@"); break ;;
    # Cargo rejects duplicate --locked. The script already supplies it.
    --locked) HAS_OFFLINE_OR_LOCKED=1 ;;
    --offline) HAS_OFFLINE_OR_LOCKED=1; USER_ARGS+=("$1") ;;
    *) USER_ARGS+=("$1") ;;
  esac
  shift
done

if [[ "$HAS_OFFLINE_OR_LOCKED" -eq 0 ]]; then
  # Test if offline check works; if so, prefer --offline for hermetic runs
  if cargo check --manifest-path "$ROOT/rust_out_shared/Cargo.toml" --offline --locked --quiet 2>/dev/null; then
    CARGO_FLAGS+=("--offline")
  fi
fi

echo "Running cargo test in rust_out_shared..."
cd "$ROOT/rust_out_shared"

# Run cargo test and capture output
set +e
CARGO_TERM_COLOR=never cargo test "${CARGO_FLAGS[@]}" "${USER_ARGS[@]}" 2>&1 | tee "$TMP_OUT"
TEST_STATUS="${PIPESTATUS[0]}"
set -e

echo ""
echo "============================================================"
echo " Test Results by Crate"
echo "============================================================"

# Ignore terminal color when parsing retained Cargo output.
PARSER_RESULT="$(python3 "$ROOT/scripts/shared_consumer_report.py" "$TMP_OUT" --require-inventory)"

echo "$PARSER_RESULT" | grep -v '^__.*__=' || true

CRATES_COUNT="$(echo "$PARSER_RESULT" | grep '^__CRATES_COUNT__=' | cut -d= -f2 || echo 0)"
TOTAL_PASSED="$(echo "$PARSER_RESULT" | grep '^__TOTAL_PASSED__=' | cut -d= -f2 || echo 0)"
TOTAL_FAILED="$(echo "$PARSER_RESULT" | grep '^__TOTAL_FAILED__=' | cut -d= -f2 || echo 0)"

echo ""
echo "============================================================"
echo " Documented Skipped Files & Exclusions"
echo "============================================================"
cat << 'SKIPS'
  - no_internal_access_test.rs:
      Owner: Kernel. Reason: Asserts __internal == (); pbrs uses a module with SealedInternal trait.
      Task: N/A (excluded by design; sealed module pattern).
  - package_disambiguation_test.rs:
      Owner: Upstream. Reason: Empty test stub in pinned upstream Google protobuf v35.1 release.
      Task: N/A (no tests present).
  - extensions_test.rs:
      Owner: Codegen. Reason: Pinned v35.1 license-only stub; typed Edition 2024 extension support is tracked separately.
      Task: N/A (no tests present).
  - edition2023 str_view cpp VIEW:
      Owner: Codegen. Reason: C++ string_view (pb.cpp.string_type=VIEW); tested as standard string.
      Task: N/A (C++-specific layout; application view API covered via as_view()/ProtoStr).
  - proto! #[cfg(bzl)] qualified paths:
      Owner: Build Tooling. Reason: Bazel-specific package path qualification (::crate::Type).
      Task: N/A (Bazel-specific; Cargo workspace build).
SKIPS
echo "  (Kernel-layout exclusions assert C++/arena implementation internals,"
echo "   not application API behavior; see docs/codegen-compatibility.md#c-kernel-boundaries.)"

echo "============================================================"
echo " Summary"
echo "============================================================"
echo "  Crates tested: $CRATES_COUNT / $EXPECTED_COUNT"
echo "  Total passed:  $TOTAL_PASSED"
echo "  Total failed:  $TOTAL_FAILED"
echo "  Exclusions documented: 5 (3 files + 2 scoped; each with owner/reason/task)"
echo "============================================================"

if [[ "$TEST_STATUS" -ne 0 || "$TOTAL_FAILED" -gt 0 ]]; then
  echo "ERROR: One or more test crates failed!" >&2
  exit 1
fi

if [[ "$CRATES_COUNT" -eq 0 || "$TOTAL_PASSED" -eq 0 ]]; then
  echo "ERROR: Zero tests ran! Expected $EXPECTED_COUNT test suites and >0 passed tests." >&2
  exit 1
fi

if [[ "$CRATES_COUNT" -ne "$EXPECTED_COUNT" ]]; then
  echo "ERROR: Expected $EXPECTED_COUNT suites to run, but found $CRATES_COUNT" >&2
  exit 1
fi

echo "SUCCESS: All $EXPECTED_COUNT suites passed against pbrs."
exit 0
