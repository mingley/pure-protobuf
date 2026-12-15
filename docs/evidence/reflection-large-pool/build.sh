#!/usr/bin/env bash
# Isolated copies of the locked 0.2.4 consumer. Never patch the checkout.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
current=df6f5030587ece3ff2419f9662f86be8742e7eeb
earlier=89e9463ff207c9ec74c45390bc21efb2e983d3df
git -C "$repo" diff --exit-code "$earlier" "$current" -- src Cargo.toml build.rs vendor/google ':!src/dynamic.rs' ':!src/table.rs'
mkdir -- "${1:?pass a new output directory}"
cd "$1"
bash "$here/../reflection-shared-cache/build.sh" "$PWD" "$current" peer
export CARGO_TARGET_DIR="$PWD/target" RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for kind in clocked metered; do ln -s "$current-$kind" "current-$kind"; done
python3 -B - <<'PY'
from pathlib import Path
import subprocess
for n in [2, 8, 64, 256, 1024, 4096]:
    schema = 'syntax="proto3"; package study;\n'
    Path("pool.proto").write_text(schema + "".join(
        f"message T{i} {{ repeated int32 ids = 1; }}\n" for i in range(n)))
    subprocess.run(["protoc", "--descriptor_set_out=pool%d.fds"%n, "pool.proto"], check=True)
PY
mkdir -p large/src
cp probe/{Cargo.toml,Cargo.lock} large/
ln -s ../probe/pbrs-0.2.4 large/pbrs-0.2.4
cp probe/src/meter.rs large/src/
{
    sed '/^fn main()/,$d' probe/src/main.rs
    cat "$here/pools.rs"
    sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs | sed '1i#[cfg(not(feature = "measure-alloc"))]'
} >large/src/main.rs

build() {
    local project=$1 name=$2 kind
    # The two consumer roots share a package name and target. Force a fresh main.
    touch "$project/src/main.rs"
    for kind in clocked metered; do
        options=()
        if [[ $kind == metered ]]; then options=(--features measure-alloc); fi
        cargo build --locked --release --manifest-path "$project/Cargo.toml" "${options[@]}"
        cp target/release/reflection-screen "$name-$kind"
    done
}

restore() {
    git -C "$repo" archive "$1" src/dynamic.rs src/table.rs | tar -x -C probe/pbrs-0.2.4
    touch probe/pbrs-0.2.4/src/{dynamic,table}.rs
}

bash "$here/tree.sh" probe/pbrs-0.2.4/src/dynamic.rs
build probe tree
build large tree-large
restore "$current"
build large current-large
restore "$earlier"
build large earlier-large
build probe earlier
for source in earlier current tree; do
    for kind in clocked metered; do
        if cmp -s "$source-$kind" "$source-large-$kind"; then
            echo "stale $source $kind consumer" >&2
            exit 1
        fi
    done
done
restore "$current"
bash "$here/layout.sh"
python3 -B "$here/capture.py"
python3 -B "$here/mixed.py"
