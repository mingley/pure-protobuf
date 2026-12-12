#!/usr/bin/env bash
# No arguments runs just the compatibility check against the current generator.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=${1:-$(cd "$here/../../.." && pwd)}
target=$(cargo metadata --manifest-path "$repo/Cargo.toml" --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p pbrs --lib --bin protoc-gen-pbrs
args=(--edition 2024 -O --extern "pbrs=$target/release/libpbrs.rlib")
while read -r dir; do
    args+=(-L "dependency=$dir")
done < <(find "$target/release" -name 'lib*' -type f -printf '%h\n' | sort -u)

check_writer() {
    mkdir -p probe
    echo 'syntax = "proto3"; message Id { int64 id = 1; }' > packet.proto
    protoc --plugin=protoc-gen-pbrs=./plugin --pbrs_out=. packet.proto
    protoc --plugin=protoc-gen-pbrs=./plugin -I "$here" --pbrs_out=. controls.proto
    protoc --plugin=protoc-gen-pbrs=./plugin -I "$repo/proto" --pbrs_out=probe \
        codec_cases.proto google/protobuf/wrappers.proto
    for value in 0 127 128 16384 -1; do
        echo "id: $value" | protoc --encode=Id packet.proto > "implicit-$value.bin"
        echo "value: $value" | protoc --encode=Present -I "$here" controls.proto > "explicit-$value.bin"
    done
    cp "$here/check.rs" .
    rustc "${args[@]}" check.rs -o check
    ./check
}

if [[ $# == 0 ]]; then
    scratch=$(mktemp -d)
    trap 'rm -rf -- "$scratch"' EXIT
    cd "$scratch"
    cp "$target/release/protoc-gen-pbrs" plugin
    check_writer
    echo 'Generated writers match protoc for implicit and optional int64 fields.'
    exit 0
fi

# The comparison uses two plugins and the same baseline runtime.
libc=${2:?codec benchmark libc rlib}
for side in base candidate; do
    (
        cd "$side"
        check_writer
        cp "$here/../varint-size-20261212/output.rs" layout.rs
        for offset in 0 16 32 48; do
            address=$(printf '0x%x' "$((0x30000 + offset))")
            rustc "${args[@]}" -C link-arg="-Wl,--section-start=.text=$address" \
                layout.rs -o "size-$offset"
        done
        bash "$here/../unknown-encode-20261212/unknown.sh" "$repo" "$libc"
    )
done
