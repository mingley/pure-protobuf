#!/usr/bin/env bash
# Immediately after each build.sh run, compile a consumer for just Rpc32.
set -euo pipefail
dir=src/tests/proof/codec_benchmark
case "${1:-}" in
    base|trial) test -x "samples/$1.time" ;;
    *) exit 2 ;;
esac
# Keep Prost in fixture creation and validation but remove its timed
# operations, and remove the second message type from the timed consumer.
sed -e '/^                "prost" => exercise(/,/^                ),$/d' \
    -e 's/let fixed = strip/assert!(!strip/;s/\&mut mode, "fixed");/\&mut mode, "fixed"));/' \
    -e '/^    if fixed {$/,$d' "$dir/src/bin/payload.rs" > "$dir/src/bin/single.rs"
cat >> "$dir/src/bin/single.rs" <<'RS'
    compare!(Rpc32);
}

#[test]
fn guide_example() {
    let data = [0x32, 1, 7, 0x32, 0, 0x32, 1, 9];
    let msg = p::Rpc32::parse(&data).unwrap();
    assert!(msg.ids().iter().eq([7, 9]));
    let peer = r::Rpc32::decode(&data[..]).unwrap();
    assert_eq!(peer.ids, [7, 9]);
    assert_eq!(msg.serialize().unwrap(), peer.encode_to_vec());
}
RS
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
flags=(--release --locked --bin single --manifest-path "$dir/Cargo.toml")
cargo build "${flags[@]}"
mkdir -p single
cp target/release/single "single/$1.time"
cargo test "${flags[@]}" guide_example -- --exact
