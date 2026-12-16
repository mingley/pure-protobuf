#!/usr/bin/env bash
# Run from the repository root with the same environment as UK-07e.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior=docs/evidence/kernel-packed-decode
dir=$(mktemp -d)
echo "Run directory $dir"
export CARGO_TARGET_DIR="$dir/target" CARGO_BUILD_JOBS=1 PYTHONPATH="$dir"
[[ $(protoc --version) == "libprotoc 35.1" ]]
: "${UPB_INCLUDE:?directory with upb/upb.h and third_party/utf8_range}"
: "${UPB_LIBRARY:?path to liblibupb.a}"
gcc -O3 -std=c11 -I docs/evidence/kernel-packed/upb-write \
    -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$prior/read.c" "$UPB_LIBRARY" -lm -o "$dir/peer"
cp "$prior/read.rs" "$dir/"
sed 's/c1637bccf34338f8907bb07937c2f8c1c10655c4/5114f45e34e3da019bd1f9854f70205154fe3b8c/' \
    "$prior/build.sh" > "$dir/build.sh"
mkdir -p "$dir/extra/src"
protoc -I"$here" --rust_out="$dir/extra/src" --rust_opt=experimental-codegen=enabled,kernel=upb control.proto
cp "$here/control.rs" "$dir/extra/src/main.rs"
for arm in base fast; do
    if [[ $arm = fast ]]; then
        patch -d "$dir/arm" -p1 < "$here/candidate.patch"
    fi
    bash "$dir/build.sh" "$dir" "$arm"
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$prior/read.rs" > "$dir/probe/src/main.rs"
    cargo build --release --locked --offline --manifest-path "$dir/probe/Cargo.toml" --features meter
    cp "$dir/target/release/kernel-packed" "$dir/$arm/split"
    cp "$prior/read.rs" "$dir/probe/src/main.rs"
    cp "$dir/probe/Cargo.toml" "$dir/probe/Cargo.lock" "$dir/extra/"
    cargo build --release --locked --offline --manifest-path "$dir/extra/Cargo.toml"
    cp "$dir/target/release/kernel-packed" "$dir/$arm/extra"
    for case in leaf prefix nested first absent repeated; do
        valgrind --tool=callgrind --quiet --collect-atstart=no --toggle-collect='*record_window*' \
            --compress-pos=no --compress-strings=no --separate-callers=32 \
            --callgrind-out-file="$dir/$arm/$case.cg" "$dir/$arm/extra" "$case"
    done
done
for input in "$dir/data/"*; do "$dir/peer" "$dir/desc" "$input"; done
python3 -B "$prior/split.py" "$dir" > "$dir/split.txt"
python3 -B "$here/controls.py" "$dir" > "$dir/controls.jsonl"
python3 -B "$here/check.py" "$dir"
if [[ ${1:-} = --check ]]; then exit; fi

: "${CPU:?a quiet CPU}"
capture() {
    local out=$1
    shift
    mkdir -p "$out"
    cat /sys/fs/cgroup/cpu.stat > "$out/pre"
    taskset -c "$CPU" python3 -B "$@" measure "$dir" > "$out/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$out/post"
    python3 -B "$@" "$out"
}
capture "$dir/quiet" "$prior/timing.py"
capture "$dir/quiet/focus" "$prior/timing.py" --focus
capture "$dir/long" "$here/long.py"
