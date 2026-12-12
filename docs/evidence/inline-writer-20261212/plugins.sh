#!/usr/bin/env bash
# Run in scratch after building the candidate in its own Cargo target directory.
set -euo pipefail
repo=${1:?exported baseline}
here=$(cd "$(dirname "$0")" && pwd)
shared=$(cargo metadata --manifest-path "$repo/Cargo.toml" --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p pbrs --lib --bin protoc-gen-pbrs
mkdir -p app/base app/candidate
cp "$shared/release/protoc-gen-pbrs" app/base/plugin
for side in base candidate; do
    if [[ $side == base ]]; then
        target=$shared/release
        lib=$target/libpbrs.rlib
    else
        target=$PWD/target/release
        lib=$(find "$target" -name 'libpbrs-*.rlib' -print -quit)
    fi
    test -f "$lib"
    args=(--edition 2024 -O --extern "pbrs=$lib")
    while read -r dir; do
        args+=(-L "dependency=$dir")
    done < <(find "$target" -name 'lib*' -type f -printf '%h\n' | sort -u)
    (
        cd "app/$side"
        if [[ $side == candidate ]]; then
            rustc "${args[@]}" "$repo/src/bin/protoc-gen-pbrs.rs" -o plugin
        fi
        rustc "${args[@]}" "$here/generator.rs" -o generate
        mkdir -p proof
        ./generate "$repo/proto"
    )
done
cmp app/candidate/proof/codec_cases.rs "$(find "$target" -path '*/pbrs/codec_cases.rs' -print -quit)"
