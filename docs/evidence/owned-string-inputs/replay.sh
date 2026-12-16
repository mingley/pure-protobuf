#!/usr/bin/env bash
# Fresh work directory. No benchmark instrumentation enters the library.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    exec python3 -B "$here/timing.py"
fi
repo=$(git -C "$here" rev-parse --show-toplevel)
before=ee944ee9643b57af38020c7d9d5afebb8cc7d3cf
after=e4daeed4ae7a4899982790ac23e0992ed3b4ac42
mkdir "$1"
cd "$1"
mkdir source base candidate
git -C "$repo" archive "$before" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C source
cp source/src/string.rs base/
git -C "$repo" show "$after:src/string.rs" > candidate/string.rs
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
proof=source/tests/proof/codec_benchmark
if [[ -z ${CACHE:-} ]]; then
    CARGO_TARGET_DIR="$PWD/target" cargo build --offline --locked --release --manifest-path "$proof/Cargo.toml"
fi
sed '/^fn sum(/,$d' "$proof/src/main.rs" > driver.rs
cat "$here/input.rs" >> driver.rs
# Reuse the paired consumer's rustc options and dependency selection.
sed -e '/^compile()/,$d' -e 's|src/src/lib.rs|source/src/lib.rs|' \
    "$here/../packed-first-write-20261216/build.sh" > library.sh
sed '/^rustc /,$d' library.sh > dependencies.sh
source dependencies.sh
(cd "$OUT_DIR" && sha256sum -c - <<'HASH'
4ac9f0ffc3954099e1ecb05e2028aaa797000a122517252203babd9cd0afb91e  pbrs/codec_cases.rs
c06e4de88697f943ea1fc46bb3493bdb0cbceb47083f78d98f153e0cbb164bda  prost/cases.rs
HASH
)
for arm in base candidate; do
    cp "$arm/string.rs" source/src/string.rs
    bash library.sh "$arm"
    for mode in time alloc; do
        extra=()
        if [[ $mode == alloc ]]; then extra=(--cfg 'feature="allocations"'); fi
        rustc "${opts[@]}" -C lto=thin --crate-name pbrs_codec_proof \
            --extern pbrs="lib$arm.rlib" --extern prost="$(lib prost)" --extern libc="$(lib libc)" \
            --extern serde_json="$(lib serde_json)" "${extra[@]}" -o "$arm.$mode" driver.rs
    done
done
taskset -c "${CPU:-2}" python3 -B "$here/counts.py" counts.json
for arm in base candidate; do python3 -B "$here/frames.py" "$arm.cg"; done
for run in timing repeat rebuild rebuild-repeat; do
    taskset -c "${CPU:-2}" python3 -B "$here/timing.py" --counts counts.json --capture "$run.json.gz"
done
python3 -B "$here/timing.py" --counts counts.json
