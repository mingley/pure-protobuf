#!/usr/bin/env bash
# Run from an isolated directory created by prepare.sh. Build one variant at a time.
set -euo pipefail
test "$(cat revision)" = 10185649e497f2b109dba410a88e9f3a23125645
arm=${1:?base, preflight or candidate}
case "$arm" in base|preflight|candidate) ;; *) exit 2 ;; esac
export CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=1.100.0
mode=${2:-time}
source dependencies.sh
(
    cd "$OUT_DIR"
    sha256sum -c - <<'HASH'
4ac9f0ffc3954099e1ecb05e2028aaa797000a122517252203babd9cd0afb91e  pbrs/codec_cases.rs
c06e4de88697f943ea1fc46bb3493bdb0cbceb47083f78d98f153e0cbb164bda  prost/cases.rs
HASH
)
cp "$arm/src/"{gen_support,wire}.rs source/src/
if [[ $mode == time ]];then
    # Rust 1.100.0, one job. No default conformance dataset in the timing build.
    bash library.sh "$arm"
    sha256sum "lib$arm.rlib" "$arm/src/"{gen_support,wire}.rs > "$arm/runtime.sha256"
elif [[ $mode == alloc || $mode == test ]];then
    sha256sum -c "$arm/runtime.sha256"
else
    exit 2
fi
if [[ $mode == test ]];then
    test "$arm" != base
    rustc --edition=2024 --test --extern pbrs="lib$arm.rlib" "${opts[@]:1}" -C lto=thin \
        "$arm/check.rs" -o "$arm/check"
    "./$arm/check"
    exit
fi
extra=()
if [[ $mode == alloc ]];then extra+=(--cfg 'feature="allocations"');fi
rustc "${opts[@]}" -C lto=thin --crate-name pbrs_codec_proof \
    --extern pbrs="lib$arm.rlib" --extern prost="$(lib prost)" --extern libc="$(lib libc)" \
    --extern serde_json="$(lib serde_json)" "${extra[@]}" -o "$arm.$mode" driver.rs
sha256sum "$arm.$mode" "$OUT_DIR"/{pbrs/codec_cases.rs,prost/cases.rs}
size "$arm.$mode"
