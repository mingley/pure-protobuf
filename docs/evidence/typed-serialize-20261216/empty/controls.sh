#!/usr/bin/env bash
# Same user operations in a second binary with other generated code in scope.
set -euo pipefail
repo=${1:?project root}
arm=${2:?base or candidate}
evidence="$repo/docs/evidence"
source dependencies.sh "$arm"
sha256sum -c "$arm/runtime.sha256"
{
    sed '/^fn sum(/,$d' source/tests/proof/codec_benchmark/src/main.rs
    sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' "$evidence/repeated-extend-20261212/append.rs"
    sed -e "/^    match op.as_str() {/r $evidence/scalar-encode-20261212/controls.rs" \
        -e "/^    match op.as_str() {/r $evidence/packed-mutation-20261212/mutation.rs" \
        -e "/^    match op.as_str() {/r $evidence/packed-output-20261212/encode.rs" \
        -e "/^    match op.as_str() {/r $evidence/long-varint-20261212/widths.rs" \
        -e "/^    match op.as_str() {/r $evidence/scalar-encode-20261212/scalars.rs" \
        "$evidence/repeated-copy-20261212/copy.rs"
} > edited.rs
{
    sed '/^fn sum(/,$d' source/tests/proof/codec_benchmark/src/main.rs
    sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' "$evidence/repeated-extend-20261212/append.rs"
    cat "$evidence/unknown-encode-20261212/unknown.rs"
} > unknown.rs
sed 's/black_box(emit(m));/black_box(emit(black_box(m)).as_slice());/;s/black_box(emit(black_box(\&message)));/black_box(emit(black_box(\&message)).as_slice());/' driver.rs > slice.rs
for name in edited unknown slice; do
    rustc "${opts[@]}" -C lto=thin --crate-name pbrs_codec_proof \
        --extern pbrs="lib$arm.rlib" --extern prost="$(lib prost)" --extern libc="$(lib libc)" \
        --extern serde_json="$(lib serde_json)" -o "$arm.$name" "$name.rs"
    sha256sum "$arm.$name" "$name.rs"
done
