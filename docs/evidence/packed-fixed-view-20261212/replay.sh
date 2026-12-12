#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../packed-wire-merge-20261212"
base=8cbf0f654fe52e396378e2253da385279a222a2a
trial=640fdd94cdad97dfeabcffeeacc18161decd08f3

report() {
    python3 -B "$prior/report.py" --dir "$1/merge"
    python3 -B "$study/cycles.py" --dir "$1/cycle"
}
if [[ $# == 0 ]]; then report "$study"; exit 0; fi
if [[ $# != 2 || -e $2 ]]; then echo "usage: bash replay.sh [--consumer|--measure NEW_DIRECTORY]" >&2; exit 2; fi

if [[ $1 == --consumer ]]; then
    # Keep the PK-14m schema and byte oracle. Both parsers can merge runs.
    # Check all six generated length calculations and all six writes.
    fixture=$(sed -e "s/^    rev=.*/    rev=$base/" \
        -e "s/then rev=[a-f0-9]*;/then rev=$trial;/" \
        -e "s/'append_wire' src\/before.rs)\" = 6/'packed_bytes' src\/before.rs)\" = 12/" \
        -e "s/'append_fixed_run' src\/after.rs)\" = 6/'fixed_run_bytes' src\/after.rs)\" = 12/" \
        "$prior/consumer.sh")
    exec bash -c "$fixture" "$prior/consumer.sh" "$2"
fi
[[ $1 == --measure ]] || exit 2
[[ $(getconf GNU_LIBC_VERSION) == glibc* && -z ${GLIBC_TUNABLES:-} ]]
mkdir -- "$2"
cd -- "$2"
bash "$study/build.sh" "$base" base
bash "$study/build.sh" "$trial" trial
sed 's/pbrs_codec_proof::main/merge::main/g;s/fresh packed setter and first write, 16 words/parse, size and write 256 fixed32 values in 8 runs/;s/4096 iterations/16 iterations/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
for label in base trial; do
    (cd merge && python3 -B "$prior/operations.py" "$label" && python3 -B ../flame.py "$label.cg")
    (cd cycle && python3 -B "$study/cycles.py" --profile "$label")
done
(cd cycle && python3 -B "$study/cycles.py" --profile prost)
for kind in merge cycle; do
    script="$study/cycles.py"
    if [[ $kind == merge ]]; then script="$prior/report.py"; fi
    (
        cd "$kind"
        python3 -B "$script" --capture samples
        GLIBC_TUNABLES=glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432 \
            python3 -B "$script" --capture heap
        if [[ $kind == merge ]]; then
            python3 -B "$script" --capture followup
            if [[ -n ${REPEAT_CPU:-} ]]; then
                taskset -c "$REPEAT_CPU" python3 -B "$script" --capture repeat
            fi
        fi
    )
done
report "$PWD"
