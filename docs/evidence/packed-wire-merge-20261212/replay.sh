#!/usr/bin/env bash
# Default to reading the saved samples. Rebuilding and timing are opt-in.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
reads="$study/../packed-wide-reads-20261211/measure_reads.py"
if [[ $# == 0 ]]; then
    for saved in "$study" "$study/branch" "$study/held"; do
        echo "$saved"
        python3 -B "$study/report.py" --dir "$saved"
        if [[ -e "$saved/paired.csv.gz" ]]; then python3 -B "$reads" "$saved/paired.csv.gz"; fi
        python3 -B "$reads" "$saved/long.csv.gz" --long
    done
    exit 0
fi
if [[ $# != 1 || -e $1 ]]; then echo 'usage: bash replay.sh [NEW_DIRECTORY]' >&2; exit 2; fi
test "$(protoc --version)" = "libprotoc 35.1"
[[ $(getconf GNU_LIBC_VERSION) == glibc* ]]
python3 - "$study/../../../tests/frontend_corpus/proto/protobuf" <<'PYTHON'
import struct
import subprocess
import sys

schema = "google/protobuf/test_messages_proto3.proto"
message = "protobuf_test_messages.proto3.TestAllTypesProto3"
def convert(mode, data):
    return subprocess.check_output(
        ["protoc", "-I", sys.argv[1], f"--{mode}={message}", schema], input=data)

values = struct.pack("<256I", *range(256))
split = b"".join(b"\x8a\x05\x80\x01" + values[i:i+128] for i in range(0, 1024, 128))
text = convert("decode", split)
assert text.splitlines() == [f"packed_fixed32: {x}".encode() for x in range(256)]
assert convert("encode", text) == b"\x8a\x05\x80\x08" + values
print("protoc verified 8 fixed32 runs and the combined output")
PYTHON
mkdir -- "$1"
cd -- "$1"
run=$PWD
base=7117f5c86dfa0fc98adcaa1cc1e4658fc950648c
trial=3c7915ac95ac30b167ae092c8f13aa2c950aa207
sed 's/pbrs_codec_proof::main/merge::main/g;s/fresh packed setter and first write, 16 words/parse, size and write 256 fixed32 values in 8 runs/;s/4096 iterations/16 iterations/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
for variant in base trial branch held; do
    ref=$base
    if [[ $variant == trial ]]; then ref=$trial; fi
    mkdir -p "build/$variant" "ids/$variant"
    (cd "build/$variant" && bash "$study/build.sh" "$ref" "$run/$variant" "$variant")
    (cd "ids/$variant" && bash "$study/controls.sh" "$ref" "$run/ids/$variant" "$variant")
done
for mode in time alloc; do
    for name in base trial; do
        exe="ids/$name.$mode"
        objcopy --dump-section .text="$name.$mode.text" "$exe" checked-elf
        sha256sum "$name.$mode.text"
    done
    cmp "base.$mode.text" "trial.$mode.text" || echo "Recheck single-run code on this build" >&2
done
python3 -B "$study/operations.py" base
python3 -B flame.py base.cg
for variant in trial branch held; do
    (
        if [[ $variant != trial ]]; then
            mkdir "$variant"
            cd "$variant"
            for mode in cpu alloc; do
                ln -s "../base.$mode" "base.$mode"
                ln -s "../$variant.$mode" "trial.$mode"
            done
        fi
        python3 -B "$study/operations.py" trial
        python3 -B "$run/flame.py" trial.cg
        python3 -B "$study/report.py" --capture samples
        GLIBC_TUNABLES=glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432 \
            python3 -B "$study/report.py" --capture heap
        if [[ $variant != held ]]; then
            python3 -B "$study/report.py" --capture followup
            if [[ -n ${REPEAT_CPU:-} ]]; then
                taskset -c "$REPEAT_CPU" python3 -B "$study/report.py" --capture repeat
            fi
        fi
        python3 -B "$study/report.py" --dir "$PWD"
    )
done
cd ids
python3 -B "$reads" paired.csv --capture trial
python3 -B "$reads" long.csv --long --capture trial
python3 -B "$reads" branch.csv --long --capture branch
python3 -B "$reads" held.csv --capture held
python3 -B "$reads" held-long.csv --long --capture held
