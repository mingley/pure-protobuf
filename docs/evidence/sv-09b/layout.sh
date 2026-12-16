set -euo pipefail
d=$CARGO_TARGET_DIR/release/build
rustc --edition 2024 layout.rs -o layout \
    --extern pbrs_grpc="$(echo "$d"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib)" \
    $(find "$d" -name out -type d -printf '-L dependency=%p ')
./layout
