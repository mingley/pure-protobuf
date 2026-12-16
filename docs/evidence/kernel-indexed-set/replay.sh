#!/usr/bin/env bash
# Run from the repository root with protoc 35.1 and the locked dependencies cached.
set -euo pipefail
: "${CPU:?select one logical CPU}"
: "${UPB_INCLUDE:?path to protobuf-4.35.1-release/libupb}"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
base=83af17c6c29a5597b75e1623f5946dbc2ed82c1d
new=36198bdf8f442a5a077fd0ad6b50c97094334497
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
echo "Results in $out"
[[ $(protoc --version) = "libprotoc 35.1" ]]
(cd "$UPB_INCLUDE" && sha256sum --check "$here/upb.sha256")
gcc -O3 -DNDEBUG -std=c11 -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$here/edit.c" "$UPB_INCLUDE/upb/upb.c" "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c" \
    -lm -o "$out/edit-c"

# Share the public Google-generated Batch fixture with the wider parse controls.
prior=docs/evidence/kernel-packed-decode
sed -E "s/git archive [a-f0-9]{40} /git archive $base /" "$prior/build.sh" > "$out/build.sh"
cp "$prior/read.rs" "$out/"
for role in base new; do
    if [[ $role = new ]]; then
        git archive "$new" src/runtime/{array,layout,decode}.rs | tar -x -C "$out/arm"
        touch "$out"/arm/src/runtime/{array,layout,decode}.rs
    fi
    bash "$out/build.sh" "$out" "$role"
done

# Reuse the same generated source and locked crate for the edit and peer runs.
export CARGO_TARGET_DIR="$out/target"
cp "$here/edit.rs" "$out/probe/src/main.rs"
sed -i 's/fresh Batch parse and drop/replace first of 256 fixed64 values/;s/8 fresh messages/1024 operations/' "$out/frames.py"
for role in base new; do
    git archive "${!role}" src/runtime/{array,layout,decode}.rs | tar -x -C "$out/arm"
    touch "$out"/arm/src/runtime/{array,layout,decode}.rs
    for mode in time count; do
        features=()
        if [[ $mode = count ]]; then features=(--features meter); fi
        cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" "${features[@]}"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$out/$role/$mode"
    done
    taskset -c "$CPU" python3 -B "$here/counts.py" "$out" "$role"
    python3 -B "$out/frames.py" "$out/$role/edit.cg"
done
taskset -c "$CPU" python3 -B "$here/timing.py" "$out" --capture
