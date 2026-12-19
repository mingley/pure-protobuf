#!/usr/bin/env bash
set -euo pipefail
out=${1:?absolute output directory}
ref=${2:?absolute bench/kernel.sh reference directory}
export LOCK=${LOCK:-"${TMPDIR:-/tmp}/pure-protobuf-bench.lock"}
export CARGO_TARGET_DIR="$out/test-target"
export BATCH_RS="$ref/adjusted-current/generated.rs" RECORDS="$ref/adjusted-current/records"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1
check() {
    local name=$1
    shift
    local log="$out/$name.log"
    flock -s "$LOCK" "$@" >"$log" 2>&1 || { tail -40 "$log"; exit 1; }
    grep -E 'Compiling pbrs |Checking pbrs |test result:|Finished .*profile' "$log"
}
check verified cargo test --locked --release -j2 --manifest-path bench/kernel/Cargo.toml --features records --test verified
check runtime cargo test --locked -j2 -p pbrs --lib --test upb_kernel --test repeated_storage
check clippy cargo clippy --locked -j2 -p pbrs --lib -- -D warnings
check alloc-only cargo check --locked -j2 -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
