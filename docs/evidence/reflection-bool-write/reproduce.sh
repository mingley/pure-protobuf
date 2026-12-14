#!/usr/bin/env bash
# Build the two locked consumers and run the paired profiles in a fresh directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
consumer="$study/../reflection-child"
prev="$study/../reflection-preflight"
last="$study/../reflection-fixed-write"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
before=00ebee46724efb9e3dc01c644c25468ba55d6a82
out="$(mktemp -d)/measure"
echo "Reproducing in $out"
export CARGO_NET_OFFLINE=true
bash "$consumer/prepare.sh" "$out"
cd "$out"
python3 -B "$study/trials.py" chunk > "$out/trial.patch"
bash "$study/prepare.sh"
for side in current checked; do
    revision=("$before")
    if [[ $side == checked ]]; then revision+=("$out/trial.patch"); fi
    for script in "$consumer/build.sh" "$prior/trace.sh" "$fresh/emissions.sh" \
                  "$prev/release.sh" "$last/minimal.sh"; do
        bash "$script" "$side" "${revision[@]}"
    done
    if [[ $side == current ]]; then
        for backend in upb python; do
            PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$consumer/check_inputs.py"
        done
    fi
    bash "$consumer/check_consumer.sh"
    bash "$study/../reflection-packed-child/packed.sh"
    bash "$fresh/wrappers.sh"
    bash "$prev/example.sh"
    bash "$study/../reflection-fixed-length/example.sh"
    bash "$study/../reflection-fixed-tail/example.sh"
    bash "$last/example.sh"
    bash "$study/../reflection-fixed-fresh/example.sh"
    bash "$study/../reflection-bool-length/example.sh"
    bash "$study/example.sh"
done
python3 -B profile.py peer
bash "$study/flames.sh" current checked
python3 -B frames.py
python3 -B spread.py current checked peer
python3 -B "$study/../reflection-packed-preflight/suffix.py"
python3 -B "$study/../reflection-bool-length/flags.py"
python3 -B "$last/measure.py" profile
taskset -c "${CPU:-2}" python3 -B "$last/measure.py" screen
taskset -c "${CPU:-2}" python3 -B "$last/measure.py" time
python3 -B "$study/review.py" "$out"
