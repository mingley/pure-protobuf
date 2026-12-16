#!/usr/bin/env bash
# One locked generated consumer and two revisions of the typed serializer.
set -euo pipefail
repo=$(cd "${1:?checkout}" && pwd)
proof=$(cd "$(dirname "$0")" && pwd)
before=1929fd847c050c42f748677f891c5dd6c2a7dc73
after=850f38e96e7ad1fb33afff167b1766a44135f23d
git -C "$repo" diff --quiet "$before" "$after" -- Cargo.toml Cargo.lock build.rs proto vendor \
    tests/proof/codec_benchmark src ':(exclude)src/gen_support.rs'
mkdir "${2:?fresh directory}"
cd "$2"
mkdir source base candidate base/src candidate/src
git -C "$repo" archive "$before" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -xf - -C source
cp source/src/{gen_support,wire}.rs base/src/
cp source/src/wire.rs candidate/src/
git -C "$repo" show "$after:src/gen_support.rs" > candidate/src/gen_support.rs
{
    sed '/^fn sum(/,$d' source/tests/proof/codec_benchmark/src/main.rs
    sed -n '/^\/\/ One indirect dispatch/,/^}/p' "$proof/../../packed-construction-20261211/packed.rs" | sed s/packed_window/output_window/
    cat "$proof/../cases.rs"
} > driver.rs
sed -e '/^compile()/,$d' -e 's|src/src/lib.rs|source/src/lib.rs|' \
    "$proof/../../packed-first-write-20261216/build.sh" > library.sh
sed '/^rustc /,$d' library.sh > dependencies.sh
echo "$before" > revision
sed "s/10185649e497f2b109dba410a88e9f3a23125645/$before/" "$proof/../build.sh" > build.sh
sha256sum -c "$proof/inputs.sha256"
