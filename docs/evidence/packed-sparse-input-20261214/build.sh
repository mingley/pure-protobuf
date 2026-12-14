#!/usr/bin/env bash
# Work in a new directory. Build base before trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=77e9d382842fa38d1ab3b7ffa34e52a71f0f5b3b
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
        cat >> "$schema" <<'PROTO'

message Batch {
  repeated int32 ids = 1;
  repeated sfixed32 samples = 2;
  bytes body = 3;
  repeated int32 times = 4;
}
PROTO
        mkdir -p "$consumer/src/bin"
        ;;
    static|extended)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        gzip -dc "$here/$1/variant.patch.gz" | patch --batch --fuzz=0 -d src -p1
        set -- trial
        ;;
    trial)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        git -C "$repo" diff "$base" 5cb5db3fd3a12eb03af71936c88928141d308b2f -- src/packed.rs src/lazy.rs | patch --batch --fuzz=0 -d src -p1
        ;;
    *) exit 2 ;;
esac
# Use the earlier consumers' public operations. Bound warm-up for large batches.
{
    sed '/^fn sum(/,$d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d;s/run(2048)/run(32)/'
    sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs" | sed 's/0\.\.2048/0..32/'
    sed '/^    let n: usize = n.parse()/a\    if strip(\&mut mode, "batch") { return batch(peer, mode, n, iters, tails); }' \
        "$here/../packed-empty-wire-20261214/consumer.rs"
    cat "$here/batch.rs"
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
sed -e 's/readrange 256/batchparse 65536/' \
    -e 's/read 256 int64 IDs, one to ten bytes each/parse one int32 then 64 KiB of sfixed32 samples/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
