#!/usr/bin/env bash
# Inspect the saved data by default. Fresh captures require a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then exec python3 -B "$study/report.py" "$study"; fi
if [[ $# != 1 ]]; then echo 'usage: bash replay.sh [NEW_DIRECTORY]' >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
rev=a822865241a80978da811354359423ae76091c36
trial=86ec778b41f6799ae942acfce097664be3cab5a0
here="$study/../packed-fixed-20261212"
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-fixed-20261212/{fixed.rs,replay.sh} \
    docs/evidence/packed-conversion-20261212/flame.py \
    docs/evidence/kernel-upb-lifecycle-20261207/message-reuse/probe.rs
[[ $(getconf GNU_LIBC_VERSION) == glibc* && -z ${GLIBC_TUNABLES:-} ]]
test "$(protoc --version)" = "libprotoc 35.1"
mkdir -- "$1"
cd -- "$1"
# Use PK-14b's clean export, locked proof consumer and independent wire check.
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
cargo build --release --locked --manifest-path "$crate/Cargo.toml"
./target/release/pbrs-codec-proof check
source <(sed -n '/^proto=google/,/^protoc .*--decode=/p' "$here/replay.sh")
sed 's/pbrs_codec_proof::main/append::main/g;s/fresh packed setter and first write, 16 words/varint append_bytes, eight runs of 32 values/;s/reused output, 4096 iterations/16 iterations/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
for version in base trial; do
    if [[ $version == trial ]]; then
        git -C "$repo" show "$trial:src/packed.rs" > base/src/packed.rs
    fi
    bash "$study/build.sh" "$version"
    python3 -B "$study/direct.py" "$version"
    python3 -B flame.py "$version.cg"
done
for exe in {base,trial}.cycle.{cpu,alloc}; do
    objcopy --dump-section .text="$exe.text" "$exe" checked-elf
    sha256sum "$exe.text"
done
python3 -B "$study/report.py" . --capture samples
GLIBC_TUNABLES=glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432 \
    python3 -B "$study/report.py" . --capture heap
python3 -B "$study/report.py" .
# Compile out the slice API completely. An inlined runtime branch can
# change the timing of the untouched append_wire path in the mixed caller.
mkdir isolated
cp -r base isolated/
(
    cd isolated
    export CARGO_TARGET_DIR="$PWD/target"
    sed -i '/^pbrs = { path/s/ }/, default-features = false }/' "$crate/Cargo.toml"
    sed -e '/^            if wire {$/,/^            }$/c\            field.append_wire(black_box(\&window).clone()).unwrap();' \
        -e 's/assert!(wire || source == "slice");/assert!(wire);/' \
        "$crate/src/bin/append.rs" > "$crate/src/bin/wire.rs"
    if grep -q 'append_bytes' "$crate/src/bin/wire.rs"; then exit 1; fi
    cargo tree --manifest-path "$crate/Cargo.toml" --depth 1
    for version in base trial; do
        pin=$rev
        if [[ $version == trial ]]; then pin=$trial; fi
        git -C "$repo" show "$pin:src/packed.rs" > base/src/packed.rs
        cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin wire
        ./target/release/wire varint wire 32 8 1
        ./target/release/wire fixed wire 4096 2 1
        objcopy --dump-section .text="$version.wire.text" target/release/wire checked-elf
        sha256sum "$version.wire.text"
    done
)
