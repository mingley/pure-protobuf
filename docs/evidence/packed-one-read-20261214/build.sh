#!/usr/bin/env bash
# Run base first in an empty directory, then a candidate in that same directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
prior="$here/../packed-sparse-input-20261214"
base=c910c5389a97f533c8d4893877b2cc126265582a
consumer=src/tests/proof/codec_benchmark
case "${1:-}" in
    base)
        source <(sed -n '/^    base)/,/^        ;;/p' "$prior/build.sh" | sed '1d;$d')
        echo 'message Ids32 { repeated int32 ids = 1; }' >> "$schema"
        ;;
    typed|direct|first)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        gzip -dc "$here/$1/variant.patch.gz" | patch --batch --fuzz=0 -d src -p1
        set -- trial
        ;;
    *) exit 2 ;;
esac

# Keep the same generated message, operations, counters and timer as PK-04an.
{
    sed '/^fn sum(/,$d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d;s/run(2048)/run(32)/'
    sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs" | sed 's/0\.\.2048/0..32/'
    sed -e '/^    match mode {$/r '"$here/operations.rs.inc" \
        -e '/^    let n: usize = n.parse()/a\    if strip(\&mut mode, "batch") { return batch(peer, mode, n, iters, tails); }' \
        "$here/../packed-empty-wire-20261214/consumer.rs"
    sed -e '/let wide =/a\    let pair = strip(\&mut mode, "pair");\n    let triple = strip(\&mut mode, "triple");' \
        -e 's/let id = if wide { 300 } else { 7 };/let ids = if wide { vec![300] } else if pair { vec![7, 9] } else if triple { vec![7, 8, 9] } else { vec![7] };/' \
        -e 's/ids: vec!\[id\]/ids: ids.clone()/' -e 's/fixture.ids.push(id)/fixture.ids = ids/' \
        "$prior/batch.rs"
} > "$consumer/src/bin/payload.rs"
{
    sed '/^fn cpu_ns(/,$d' "$consumer/src/main.rs"
    cat "$here/stages.rs"
} > "$consumer/src/bin/stages.rs"

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
args=(--locked --release --manifest-path "$consumer/Cargo.toml")
cargo build "${args[@]}" --bin payload
cp target/release/payload "samples/$1.time"
cargo build "${args[@]}" --features allocations --bin payload --bin stages
cp target/release/payload "samples/$1.alloc"
cd samples
../target/release/stages > "$1-stages.csv"
driver="$here/../packed-widths-20261213/profile.sh"
sed -e 's/readrange 256/read 1/' \
    -e 's/read 256 int64 IDs, one to ten bytes each/parse and sum one int32 ID in Rpc32/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
