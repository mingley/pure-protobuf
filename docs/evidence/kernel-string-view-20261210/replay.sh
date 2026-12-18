#!/usr/bin/env bash
# Run one Google-generated getter test against both Rust runtimes.
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
protoc=${PROTOC:-protoc}
if [[ "$("$protoc" --version)" != "libprotoc 36.2" ]]; then
    echo "Set PROTOC to protoc 36.2 for this comparison." >&2
    exit 1
fi
probe=$(mktemp -d)
trap 'rm -rf -- "$probe"' EXIT
mkdir -p "$probe/src" "$probe/tests" "$probe/google" "$probe/native"
ln -s "$repo" "$probe/pbrs"
"$protoc" --proto_path="$repo/proto" --rust_out="$probe/src" \
    --rust_opt=experimental-codegen=enabled,kernel=upb "$repo/proto/person.proto"
{
    printf '%s\n' 'use string_view_probe::Person;' 'use protobuf as pbrs;' 'use std::borrow::Cow;' '#[test]'
    sed -n '/^fn generated_string_getter_borrows_valid_utf8_and_replaces_invalid_sequences()/,/^}/p' \
        "$repo/rust_out_person/tests/roundtrip.rs"
} > "$probe/tests/roundtrip.rs"

for runtime in google native; do
    cat > "$probe/$runtime/Cargo.toml" <<'TOML'
[package]
name = "string_view_probe"
version = "0.0.0"
edition = "2024"
publish = false
[lib]
path = "../src/generated.rs"
[[test]]
name = "roundtrip"
path = "../tests/roundtrip.rs"
[dependencies]
TOML
done
cat >> "$probe/google/Cargo.toml" <<'TOML'
protobuf = { package = "google-protobuf", version = "=0.36.2-release" }
protobuf-macros = "=0.36.2-release"
TOML
echo 'protobuf = { package = "pbrs", path = "../pbrs" }' >> "$probe/native/Cargo.toml"
cargo test --manifest-path "$probe/google/Cargo.toml" --test roundtrip

# Google consumes pristine output. Prepare the temporary copy only for pbrs.
rustc --edition=2021 "$repo/scripts/prepare-rust-out.rs" -o "$probe/prepare"
"$probe/prepare" "$probe/src"
cargo test --manifest-path "$probe/native/Cargo.toml" --test roundtrip
