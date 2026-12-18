#!/usr/bin/env bash
# Opt-in comparison with the v36.2 Rust runtime and its original collection tests.
set -euo pipefail

protoc=${PROTOC36:-protoc}
if [[ "$("$protoc" --version)" != "libprotoc 36.2" ]]; then
    echo 'Set PROTOC36 to the protoc 36.2 executable.' >&2
    exit 1
fi
root=$(git rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
ln -s "$root" "$work/repo"
mkdir -p "$work/rust/test/shared" "$work/generated"

# Verify the exact sources before extracting any executable test code.
for file in unittest.proto unittest_import.proto map_unittest.proto \
    shared/accessors_repeated_test.rs shared/accessors_map_test.rs; do
    curl -fsSL "https://raw.githubusercontent.com/protocolbuffers/protobuf/v36.2/rust/test/$file" \
        -o "$work/rust/test/$file"
done
(cd "$work/rust/test" && sha256sum -c - <<'SHA'
525e7b94d5532f42e2580291f67394f75ec633d9a38d6dfdc26d04b6beb58af7  unittest.proto
ea90d298059efe3dc05d4eba385c044c0e86cd8e281aa3580d6742551ce62ffb  unittest_import.proto
83b42f84877ffd5dc0de05c8321909db04fe782ae5bd99e83d087843f719f98e  shared/accessors_repeated_test.rs
3de1d1ef5ba54330ecdc448a96f74216c1e4f7167d53fafbecc4fe9df5f3c0b3  map_unittest.proto
40af11c0f12357409b2e4d1bb2d049b585814cdcb342a849316b33306a689434  shared/accessors_map_test.rs
SHA
)
"$protoc" -I "$work" --rust_out="$work/generated" \
    --rust_opt=experimental-codegen=enabled,kernel=upb \
    rust/test/unittest.proto rust/test/unittest_import.proto rust/test/map_unittest.proto

cp -R "$root/bench/src/peer_gen/gpb36_person" "$work/person"
cp -R "$root/bench/src/peer_gen/gpb36_tat" "$work/all_types"
cat >"$work/upstream.rs" <<'RS'
extern crate pbrs as protobuf;
#[path = "person/generated.rs"]
mod person;
use person::Person;
#[path = "all_types/generated.rs"]
mod all_types;
#[path = "repo/rust_out_person/tests/roundtrip/map_membership.rs"]
mod map_membership;
#[path = "repo/rust_out_person/tests/roundtrip/repeated_mut.rs"]
mod repeated_mut;
#[path = "generated/rust/test/generated.rs"]
mod generated;
use generated::{test_all_types::NestedMessage, TestAllTypes, TestMap};
use googletest::prelude::*;
RS
sed -n '250,308p' "$work/rust/test/shared/accessors_repeated_test.rs" >>"$work/upstream.rs"
test "$(grep -c '^fn test_repeated_message_iter_mut_' "$work/upstream.rs")" = 3

sed -n '431,439p' "$work/rust/test/shared/accessors_map_test.rs" >>"$work/upstream.rs"
grep -q '^fn test_map_contains_key()' "$work/upstream.rs"

for runtime in google native; do
    mkdir "$work/$runtime"
    manifest="$work/$runtime/Cargo.toml"
    cat >"$manifest" <<'TOML'
[package]
name = "collection_probe"
version = "0.0.0"
edition = "2021"
publish = false
[[test]]
name = "upstream"
path = "../upstream.rs"
[dev-dependencies]
googletest = "=0.14.3"
TOML
    if [[ "$runtime" == google ]]; then
        echo 'pbrs = { package = "google-protobuf", version = "=0.36.2-release" }' >>"$manifest"
    else
        rustc --edition=2021 "$root/scripts/prepare-rust-out.rs" -o "$work/prepare"
        "$work/prepare" "$work/person" "$work/all_types" "$work/generated"
        echo 'pbrs = { path = "../repo", default-features = false }' >>"$manifest"
    fi
    echo "Testing $runtime"
    cargo test --manifest-path "$manifest" --tests
done
