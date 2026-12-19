#!/usr/bin/env bash
# The scratch source is left with mixed.patch applied by build.sh.
set -euo pipefail
out=${1:?output of build.sh}
[[ $out == /* && -s $out/versions.txt ]]
export BATCH_RS="$out/generated/generated.rs" CARGO_TARGET_DIR="$out/check"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
args=(--locked --manifest-path "$out/source/bench/kernel/Cargo.toml" --bin kernel-bench)
case ${2:-native} in
    native) cargo test "${args[@]}" ;;
    miri)
        # No foreign allocation hooks, timers or filesystem work under Miri.
        export MIRIFLAGS="-Zmiri-strict-provenance"
        cargo +nightly miri test "${args[@]}" -- --test-threads=1
        ;;
    *) exit 2 ;;
esac
