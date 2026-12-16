set -eu -o pipefail
repo=$1
arm=$2
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
proof=src/tests/proof/codec_benchmark
mkdir -p "$proof/src/bin"
{
    sed -n '/^fn cpu_ns(/,/^}/p' main.rs.orig
    sed -n '/^use pbrs::/p; /^use std::/p; /^fn expected(/,/^}/p' "$repo/docs/evidence/packed-fixed-20261212/fixed.rs" |sed 's/Parse, Serialize/Serialize/'
    sed '/"prost" => run(/,$d' "$repo/docs/evidence/packed-replace-20261212/replace.rs"
    echo '_ => panic!("pbrs only"), } }'
} > "$proof/src/bin/fixed.rs"
cargo build --release --locked --offline --bin fixed --manifest-path "$proof/Cargo.toml"
cp target/release/fixed "$arm.fixed"
sha256sum "$arm.fixed" "$proof/src/bin/fixed.rs"
"./$arm.fixed" pbrs copy 16 10
