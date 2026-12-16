set -euo pipefail
d=$CARGO_TARGET_DIR/release/build
for t in prost_codec sv09_streaming bidi_completion rpc byte_budget_public;do
    rustc --edition 2024 --cfg 'feature="prost"' --test "src/pbrs-grpc/tests/$t.rs" -o "$t" \
    --extern pbrs_grpc="$(echo "$d"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib)" \
    --extern prost="$(echo "$d"/prost/*/out/libprost-*.rlib)" \
    --extern socket2="$(echo "$d"/socket2/*/out/libsocket2-*.rlib)" \
    --extern tokio="$(echo "$d"/tokio/*/out/libtokio-*.rlib)" \
    $(find "$d" -name out -type d -printf '-L dependency=%p ')
    ./"$t" --test-threads=1
    rm -- "$t"
done
