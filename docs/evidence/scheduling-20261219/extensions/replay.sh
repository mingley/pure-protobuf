#!/usr/bin/env bash
# Run at the repository root after scripts/conformance.sh. Compare stdout with results.csv.
set -euo pipefail
export REAL_PROTOC="${PROTOC:-$PWD/target/conformance-build/protoc}"
[[ "$("$REAL_PROTOC" --version)" == 'libprotoc 35.1' ]]
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# Repeat the previous all-input invocation, including its original input order.
mapfile -t inputs < <(
  git show 7d65afde2f2a774a9d754d0404891ae4949841eb:tests/rust_out_conformance/build.rs |
    sed -n '/^const SCHEMAS:/,/^\];/p' | grep -oE '"[^"]+\.proto"' | tr -d '"'
)
[[ ${#inputs[@]} == 14 ]]
"$REAL_PROTOC" -I third_party/protobuf/src -I third_party/protobuf --include_imports \
  --descriptor_set_out "$tmp/reference.fds" "${inputs[@]}"

# A fresh compiler path causes Cargo to regenerate each profile's bindings.
export PROTOC="$tmp/protoc" CALLS="$tmp/calls"
cat > "$PROTOC" <<'SH'
#!/usr/bin/env bash
set -eu
printf '%s\n' invocation "$@" >> "$CALLS"
exec "$REAL_PROTOC" "$@"
SH
chmod +x "$PROTOC"

echo mode,tests_passed,modules,module_descriptors,fixture_calls,combined_bytes,combined_sha256
for mode in rust-out rust-out-registered rust-out-embedded rust-out-formats; do
  args=()
  case "$mode" in
    rust-out-registered) args=(--features registered-extensions) ;;
    rust-out-embedded) args=(--features embedded-extensions) ;;
    rust-out-formats) args=(--features formats) ;;
  esac
  : > "$CALLS"
  cargo test --locked --manifest-path tests/rust_out_conformance/Cargo.toml "${args[@]}" \
    | tee "$tmp/tests" >&2
  passed="$(awk '/^test result: ok/ {print $4}' "$tmp/tests")"
  [[ "$passed" -gt 0 ]]
  modules="$(grep -c '^--rust_out=.*/bindings/' "$CALLS")"
  sets="$(grep -c '/bindings/[^/]*/schema.fds$' "$CALLS" || true)"
  fixtures="$(grep -c '^--rust_out=.*/extension_policy$' "$CALLS" || true)"
  [[ "$modules" == 14 && "$(grep -c '^invocation$' "$CALLS")" == "$((modules+fixtures))" ]]
  out="$(sed -n 's|^--rust_out=\(.*\)/bindings/[^/]*$|\1|p' "$CALLS" | sort -u)"
  bytes=0 digest=-
  if [[ "$mode" == rust-out-registered || "$mode" == rust-out-formats ]]; then
    [[ "$sets" == "$modules" ]]
    cmp "$tmp/reference.fds" "$out/schemas.fds" >&2
    bytes="$(wc -c < "$out/schemas.fds")"
    digest="$(sha256sum "$out/schemas.fds" | cut -d ' ' -f1)"
  else
    [[ "$sets" == 0 && ! -e "$out/schemas.fds" ]]
  fi
  echo "$mode,$passed,$modules,$sets,$fixtures,$bytes,$digest"
done
