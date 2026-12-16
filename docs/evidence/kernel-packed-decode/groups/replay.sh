#!/usr/bin/env bash
# Run from the repository root. --patches needs no compiler or CPU allocation.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior=docs/evidence/kernel-packed-decode
base=61b9ac333a13dc20ee761594c3d9d0b238ead1ab
out=${1:?absolute scratch path}
[[ $out == /* ]]
export PYTHONDONTWRITEBYTECODE=1
case ${2:---check} in
    --capture)
        for run in focus all; do
            cpu=${CPU:?quiet core for full run}
            args=()
            if [[ $run = focus ]]; then
                cpu=${FOCUS_CPU:?quiet core for focused run}
                args=(--focus)
            fi
            mkdir "$out/$run"
            cat /sys/fs/cgroup/cpu.stat > "$out/$run/pre"
            taskset -c "$cpu" python3 -B "$prior/timing.py" "${args[@]}" measure "$out" > "$out/$run/timing.jsonl"
            cat /sys/fs/cgroup/cpu.stat > "$out/$run/post"
        done
        python3 -B "$here/check.py" "$out"
        exit ;;
    --patches|--check) ;;
    *) echo "Use --patches, --check or --capture" >&2; exit 2 ;;
esac
[[ ! -e $out ]]
mkdir -p "$out/trial"
git archive "$base" src/runtime/decode.rs tests/upb_kernel/decode.rs | tar -xf - -C "$out/trial"
for name in groups groups-test; do
    patch -d "$out/trial" --fuzz=0 -p1 < "$here/$name.patch"
done
(cd "$out/trial" && sha256sum --check - <<'SUMS'
0e09f45950d25441be5941105cfe3c362842c62988c6ce349f7172e53f832882  src/runtime/decode.rs
fab9082ef0122e999f5b916cce547a98f1b9a041112dfbcfcad695e203792ff8  tests/upb_kernel/decode.rs
SUMS
)
if [[ ${2:-} = --patches ]]; then exit; fi

export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=1.100.0
[[ $(protoc --version) == "libprotoc 35.1" ]]
inc=${UPB_INCLUDE:?path to the libupb directory of protobuf 4.35.1-release}
(cd "$inc" && sha256sum --check "$OLDPWD/docs/evidence/kernel-indexed-set/upb.sha256")
flags=(-O3 -DNDEBUG -std=c11 -I"$inc" -I"$inc/third_party/utf8_range")
gcc "${flags[@]}" -c "$inc/upb/upb.c" -o "$out/upb.o"
gcc "${flags[@]}" -c "$inc/third_party/utf8_range/utf8_range.c" -o "$out/utf8.o"
ar rcs "$out/liblibupb.a" "$out/upb.o" "$out/utf8.o"
sha256sum "$out/liblibupb.a"
gcc -O3 -std=c11 -I docs/evidence/kernel-packed/upb-write \
    -I"$inc" -I"$inc/third_party/utf8_range" "$prior/read.c" "$out/liblibupb.a" -lm -o "$out/peer"
cp "$prior/read.rs" "$out/"
sed "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" "$prior/build.sh" > "$out/build.sh"
for arm in base fast; do
    if [[ $arm = fast ]]; then
        cp "$out/trial/src/runtime/decode.rs" "$out/arm/src/runtime/decode.rs"
    fi
    bash "$out/build.sh" "$out" "$arm"
    # Split input has two occurrences. Compare the output to one canonical run.
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$prior/read.rs" > "$out/probe/src/main.rs"
    cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" --features meter
    cp "$out/target/release/kernel-packed" "$out/$arm/split"
    cp "$prior/read.rs" "$out/probe/src/main.rs"
done
for input in "$out/data/"*; do "$out/peer" "$out/desc" "$input"; done
python3 -B "$prior/split.py" "$out" > "$out/split.txt"
python3 -B "$prior/by-value/profile.py" "$out" > "$out/profile.jsonl"
python3 -B "$prior/by-value/check.py" "$out"
