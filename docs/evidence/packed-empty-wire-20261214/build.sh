#!/usr/bin/env bash
# Run in one empty directory, base first and then trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=05b96f55935335c1f71618b720117bdc0c48fbeb
consumer=src/tests/proof/codec_benchmark
case "${1:-}" in
    base)
        test ! -e target
        mkdir src samples
        git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark | tar -x -C src
        schema=src/proto/codec_cases.proto
        sed -n '/^message Rpc {/,/^}/p' "$schema" > original.proto
        sed -e 's/message Rpc {/message Rpc32 {/' -e 's/repeated int64/repeated int32/' original.proto >> "$schema"
        sed -e 's/message Rpc {/message RpcFixed {/' -e 's/repeated int64/repeated sfixed32/' original.proto >> "$schema"
        mkdir -p "$consumer/src/bin"
        ;;
    trial|existing)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        if [[ $1 == existing ]]; then
            gzip -dc "$here/existing/guard.patch.gz" | patch --batch --fuzz=0 -d src -p1
            set -- trial
        else
            git -C "$repo" diff "$base" 23d33a7c95a9f4af3b5594c563d9def2e3cdc00c -- src/codegen/parse.rs src/generated | patch --batch --fuzz=0 -d src -p1
        fi
        ;;
    *) exit 2 ;;
esac
{
    sed '/^fn sum(/,$d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
    sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs"
    cat "$here/consumer.rs"
} > "$consumer/src/bin/payload.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin payload --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/payload "samples/$1.$mode"
done
cd samples
driver="$here/../packed-widths-20261213/profile.sh"
sed -e 's/readrange 256/empty 1/' -e 's/read 256 int64 IDs, one to ten bytes each/parse an empty packed int32 run and read the IDs/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
