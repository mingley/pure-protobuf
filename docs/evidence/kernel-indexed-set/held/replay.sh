#!/usr/bin/env bash
# From the repository root, with cached dependencies and protoc 35.1.
set -euo pipefail
: "${UPB_INCLUDE:?set UPB_INCLUDE to protobuf-4.35.1-release/libupb}"
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
echo "Results in $out"
base=0196d06463d1758445f9183fd6505edc5edfe708
new=941864b7fce60fd8fdca6bf045b45c527f918f91
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true
[[ $(protoc --version) = "libprotoc 35.1" ]]
prior=docs/evidence/kernel-indexed-set
mkdir -p "$out"
sed -n '1,/^fi$/p' docs/evidence/kernel-packed-decode/build.sh |
    sed -E "s/git archive [a-f0-9]{40} /git archive $base /" > "$out/prepare.sh"
cp "$prior/edit.rs" "$out/read.rs"
bash "$out/prepare.sh" "$out" base
cp "$here/edit-view.rs" "$out/probe/src/"
for role in base new; do
    mkdir -p "$out/$role"
    if [[ $role == new ]]; then
        git show "$new:src/runtime/array.rs" > "$out/arm/src/runtime/array.rs"
    fi
    for mode in time count; do
        features=()
        if [[ $mode == count ]]; then features=(--features meter); fi
        cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" "${features[@]}"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$out/$role/$mode"
    done
    cache="$CARGO_TARGET_DIR/release/build"
    deps=()
    for dir in "$cache"/*/*/out; do deps+=(-L "dependency=$dir"); done
    pb=("$cache"/pbrs/*/out/*.rlib)
    bytes=("$cache"/bytes/*/out/*.rlib)
    for shape in cycle fixed; do
        flags=()
        if [[ $shape == cycle ]]; then flags=(--cfg cycle); fi
        rustc -C opt-level=3 --edition=2021 "${deps[@]}" --extern protobuf="${pb[0]}" \
            --extern bytes="${bytes[0]}" "${flags[@]}" "$out/probe/src/edit-view.rs" -o "$out/$role-$shape"
    done
    taskset -c "${CPU:-2}" python3 -B "$prior/counts.py" "$out" "$role"
done
(cd "$UPB_INCLUDE" && sha256sum --check "$OLDPWD/$prior/upb.sha256")
inc="$UPB_INCLUDE"
flags=(-O3 -DNDEBUG -std=c11 -I"$inc" -I"$inc/third_party/utf8_range")
gcc "${flags[@]}" -c "$inc/upb/upb.c" -o "$out/upb.o"
gcc "${flags[@]}" -c "$inc/third_party/utf8_range/utf8_range.c" -o "$out/utf8.o"
for shape in fixed cycle; do
    if [[ $shape == cycle ]]; then flags+=(-DCYCLE); fi
    gcc "${flags[@]}" "$here/edit-view.c" "$out/upb.o" "$out/utf8.o" -lm -o "$out/c-$shape"
done
taskset -c "${CPU:-2}" python3 -B "$here/profile.py" "$out"
sed -e 's/kernel_packed::record_window/edit_view::record_window/g' \
    -e 's/fresh Batch parse and drop/cycle through 256 fixed64 fields using a held view/' \
    -e 's/8 fresh messages/16384 edits/' "$out/frames.py" > "$out/views.py"
for role in base new; do python3 -B "$out/views.py" "$out/$role-cycle-held.cg"; done
taskset -c "${CPU:-2}" python3 -B "$here/timing.py" "$out" --capture
