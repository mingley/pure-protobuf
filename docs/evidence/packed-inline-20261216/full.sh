set -euo pipefail
repo=$1
bash prepare-full.sh "$repo"
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
proof=full/src/tests/proof/codec_benchmark
for arm in base natural; do
    cp "$arm-generated.rs" "$proof/cohort.rs"
    cargo build --release --locked --offline --bin pbrs-codec-proof --bin isolated --manifest-path "$proof/Cargo.toml"
    cp target/release/pbrs-codec-proof "full/$arm.time"
    cp target/release/isolated "full/$arm.isolated"
    sha256sum "full/$arm.time" "full/$arm.isolated" "$proof/src/bin/isolated.rs" "$proof/cohort.rs"
    size "full/$arm.time" "full/$arm.isolated"
done
