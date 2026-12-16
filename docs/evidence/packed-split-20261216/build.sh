set -euo pipefail
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
manifest=src/tests/proof/codec_benchmark/Cargo.toml
entry=src/tests/proof/codec_benchmark/src/main.rs
feature=()
if [[ "$1" == *.alloc ]]; then feature+=(--features allocations);fi
cargo build --release --locked --offline --bin pbrs-codec-proof --manifest-path "$manifest" "${feature[@]}"
cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$1"
./"$1" pbrs constset 16 1000
sha256sum "$1" "$entry" src/src/packed.rs "$manifest" src/tests/proof/codec_benchmark/Cargo.lock
find target/release/build -path "*/out/pbrs/codec_cases.rs" -o -path "*/out/prost/cases.rs" | sort | xargs sha256sum
