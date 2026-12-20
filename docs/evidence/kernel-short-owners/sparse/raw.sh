#!/usr/bin/env bash
# Exercise private raw access against the identical patch, away from the
# frozen benchmark source. Reuse the verification target if available.
set -euo pipefail
out=${1:?absolute output from sparse/build.sh}
mode=${2:-native}
here=$(cd "$(dirname "$0")" && pwd)
[[ $out == /* && -s $out/versions.txt ]]
src=$out/raw-source
if [[ $mode == native ]]; then
    mkdir "$src"
    git archive 353b28fc32ee77022d7f00cb2420cb8a1ca40ec6 \
        Cargo.toml Cargo.lock README.md build.rs src protobuf-tonic pbrs-grpc \
        examples/{greeter,axum-cohost,tonic-ports} | tar -x -C "$src"
    patch --batch --fuzz=0 -d "$src" -p1 < "$here/sparse.patch"
    diff -qr "$out/source/src" "$src/src"
    cat "$here/raw.rs" >> "$src/src/runtime/byte_run.rs"
fi
export CARGO_TARGET_DIR="$out/check" CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
export CARGO_INCREMENTAL=0
args=(--locked --manifest-path "$src/Cargo.toml" -p pbrs --no-default-features --lib)
case $mode in
    native) cargo test "${args[@]}" ;;
    miri)
        export MIRIFLAGS="-Zmiri-strict-provenance"
        cargo +nightly miri test "${args[@]}" -- runtime::byte_run:: --test-threads=1
        ;;
    *) exit 2 ;;
esac
