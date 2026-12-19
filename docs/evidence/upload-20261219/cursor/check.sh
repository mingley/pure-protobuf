#!/usr/bin/env bash
set -euo pipefail
out=${1:?absolute output directory}
ref=${2:?absolute bench/kernel.sh reference directory}
: "${LOCK:?shared benchmark lock path}"
: "${CARGO_TARGET_DIR:?debug build directory}"
export BATCH_RS="$ref/adjusted-current/generated.rs" RECORDS="$ref/adjusted-current/records"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1
check() {
    local name=$1
    shift
    local log="$out/$name.log"
    flock -s "$LOCK" "$@" >"$log" 2>&1 || { tail -40 "$log"; exit 1; }
    grep -E 'Compiling pbrs |Checking pbrs |test result:|Finished .*profile' "$log"
}
# This profile changes debug tests only, to distinguish shared builds.
check runtime cargo --config 'profile.test.package.pbrs.codegen-units=29' test --locked -p pbrs --lib --test upb_kernel --test repeated_storage
check verified cargo --config 'profile.test.package.pbrs.codegen-units=29' test --locked --manifest-path bench/kernel/Cargo.toml --features records --test verified
check clippy cargo clippy --config 'profile.dev.package.pbrs.codegen-units=29' --locked -p pbrs --lib -- -D warnings
if [[ -n ${MIRI_TARGET_DIR:-} ]]; then
    export CARGO_TARGET_DIR="$MIRI_TARGET_DIR" MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance"
    check miri cargo +nightly miri test --locked -p pbrs --no-default-features --lib runtime::decode::strings::tests
fi
