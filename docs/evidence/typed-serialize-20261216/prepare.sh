#!/usr/bin/env bash
# Prepare only an isolated directory. Do not build or run measurements here.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "${1:?checkout}" && pwd)
rev=10185649e497f2b109dba410a88e9f3a23125645
mkdir "${2:?fresh directory}"
cd "$2"
mkdir source
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark tests/runtime.rs \
    docs/evidence/packed-construction-20261211/packed.rs \
    docs/evidence/packed-first-write-20261216/build.sh | tar -xf - -C source
test "$(git -C "$repo" rev-parse "$rev")" = "$rev"
for arm in base preflight candidate; do
    mkdir -p "$arm/src" "$arm/tests"
    cp source/src/{gen_support,wire}.rs "$arm/src/"
    cp source/tests/runtime.rs "$arm/tests/"
    if [[ $arm != base ]];then
        patch -d "$arm" -p1 < "$here/$arm.patch"
        {
            echo 'use pbrs::prelude::*;'
            echo '#[test]'
            sed -n '/^fn typed_serialization_preflights_the_wire_size_before_allocating()/,/^}/p' "$arm/tests/runtime.rs"
        } > "$arm/check.rs"
    fi
done
{
    sed '/^fn sum(/,$d' source/tests/proof/codec_benchmark/src/main.rs
    sed -n '/^\/\/ One indirect dispatch/,/^}/p' source/docs/evidence/packed-construction-20261211/packed.rs | sed s/packed_window/output_window/
    cat "$here/cases.rs"
} >driver.rs
# Use the same direct linker and external dependency choices as the previous packet.
sed -e '/^compile()/,$d' -e 's|src/src/lib.rs|source/src/lib.rs|' \
    source/docs/evidence/packed-first-write-20261216/build.sh > library.sh
sed '/^rustc /,$d' library.sh > dependencies.sh
sha256sum driver.rs {base,preflight,candidate}/src/{gen_support,wire}.rs source/tests/proof/codec_benchmark/Cargo.lock > inputs.sha256
echo "$rev" > revision
