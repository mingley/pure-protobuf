#!/usr/bin/env bash
# Use the generated consumer from build.sh in the same target directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
target=${CARGO_TARGET_DIR:?set an absolute, private build directory}
app="$target/nested-probe"
mkdir -p "$app/src"
cp "$target/record-probe"/{Cargo.toml,Cargo.lock,build.rs} "$app/"
sed -i 's/^name = "codec-pbrs"$/name = "codec-pbrs-nested"/' "$app/Cargo.toml" "$app/Cargo.lock"
{
    sed '/^use pbrs::rt::Bytes;/,$d' "$target/record-probe/src/main.rs"
    cat "$here/nested.rs"
} > "$app/src/main.rs"
cargo build --locked --release --features allocations --manifest-path "$app/Cargo.toml"
"$target/release/codec-pbrs-nested"
