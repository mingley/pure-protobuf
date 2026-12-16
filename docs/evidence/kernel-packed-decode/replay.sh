#!/usr/bin/env bash
# From the repository root. Use CPU=<number> and the pinned C upb inputs.
set -euo pipefail
: "${UPB_INCLUDE:?directory with upb/upb.h and third_party/utf8_range}"
: "${UPB_LIBRARY:?path to liblibupb.a}"
: "${CPU:?a quiet CPU}"
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
echo "Measurements in $out"
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 PYTHONPATH="$out"
[[ $(protoc --version) == "libprotoc 35.1" ]]
gcc -O3 -std=c11 -I docs/evidence/kernel-packed/upb-write \
    -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$here/read.c" "$UPB_LIBRARY" -lm -o "$out/peer"
for arm in base fast; do
    if [[ $arm = fast ]]; then
        git show 96a1c6a2a44a013545f5693fcf50dea7bf4a618d:src/runtime/decode.rs \
            > "$out/arm/src/runtime/decode.rs"
        echo "c8191bb7e28f367d6cca7ba84114614d220c9943ff69ef025c3be4afd9cee75a  $out/arm/src/runtime/decode.rs" | sha256sum --check -
    fi
    bash "$here/build.sh" "$out" "$arm"
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$here/read.rs" > "$out/probe/src/main.rs"
    cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" --features meter
    cp "$out/target/release/kernel-packed" "$out/$arm/split"
    cp "$here/read.rs" "$out/probe/src/main.rs"
done
for input in "$out/data/"*; do "$out/peer" "$out/desc" "$input"; done
python3 -B "$here/split.py" "$out" > "$out/split.txt"
python3 -B "$here/check.py" "$out"
if [[ ${1:-} = --check ]]; then exit; fi
for mode in full focus; do
    dir=$out
    flag=()
    if [[ $mode = focus ]]; then
        dir=$out/focus
        mkdir "$dir"
        flag=(--focus)
    fi
    cat /sys/fs/cgroup/cpu.stat > "$dir/pre"
    taskset -c "$CPU" python3 -B "$here/timing.py" "${flag[@]}" measure "$out" > "$dir/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$dir/post"
    python3 -B "$here/timing.py" "${flag[@]}" "$dir"
done
