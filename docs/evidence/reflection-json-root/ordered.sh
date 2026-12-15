#!/usr/bin/env bash
# Run after build.sh. Keep default-map outputs and the locked consumer intact.
set -euo pipefail
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "${1:?pass the completed study directory}"
source_pin=a999961defecb36ae6d34fa96118b65e28a7fca1
test "$(cat after/source)" = "$source_pin"
git -C "$repo" show "$source_pin:src/json.rs" | cmp - probe/pbrs-0.2.4/src/json.rs
scratch=$(mktemp -d "$PWD/ordered.XXXXXXXX")
cp -R probe "$scratch/probe"
git -C "$repo" archive "$source_pin" tests/json_nested_descriptors.rs \
    tests/fixtures/json_nested_descriptors.fds | tar -xf - -C "$scratch/probe"
ln -s pbrs-0.2.4/vendor "$scratch/probe/vendor"
manifest=$scratch/probe/Cargo.toml
sed -i -e 's/^serde_json = "=1.0.157"$/serde_json = { version = "=1.0.157", features = ["preserve_order"] }/' \
    -e '/^\[features\]/a json = ["native"]' "$manifest"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_TARGET_DIR="$scratch/target"
cargo test --manifest-path "$manifest" --features json --test json_nested_descriptors
cargo tree --manifest-path "$manifest" --locked --features json -e features -i serde_json |
    grep 'serde_json feature "preserve_order"'
cargo run --manifest-path "$manifest" --locked --features json --bin json-names \
    -- check forward > "$scratch/ordered.check"
cmp after/clocked.check "$scratch/ordered.check"
wc -l "$scratch/ordered.check"
