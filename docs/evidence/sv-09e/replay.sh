#!/usr/bin/env bash
# Validate the archived results by default. Only "run" builds and profiles.
set -euo pipefail
unset PYTHONOPTIMIZE
cd "$(dirname "$0")"
here=$PWD
sha256sum --quiet -c SHA256SUMS
python3 -B test_gate.py
python3 -B gate.py cg1.jsonl cg2.jsonl count.jsonl | cmp - summary.jsonl
python3 -B gate.py cg1.jsonl cg2.jsonl count.jsonl r-cg.jsonl r-count.jsonl \
    --dispatch single router | cmp - both.jsonl
tail -1 both.jsonl
case "${1:-check}" in
    check) exit 0 ;;
    prepare|run) ;;
    *) echo 'Choose check, prepare, or run.' >&2; exit 2 ;;
esac
: "${root:?set root to the absolute repository path}"
: "${2:?use a fresh absolute output path outside the checkout}"
[[ "$root" == /* && "$2" == /* ]]
mkdir "$2"
cp setup.sh build.sh probe.rs live.rs server.patch run.py gate.py "$2/"
cd "$2"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$PWD/target"
unset MODES LD_PRELOAD BENCH_ALLOC_FILE
bash setup.sh
(cd src && sha256sum -c "$here/base.sha256")
if [[ $1 == run ]]; then
    bash build.sh base
fi
patch -d src --batch --fuzz=0 -p1 < server.patch
(cd src && sha256sum -c "$here/candidate.sha256")
if [[ $1 == prepare ]]; then
    exit 0
fi
bash build.sh candidate
for arm in base candidate; do
    for mode in count time; do
        expected=$(awk -v file="$mode.rs" '$2 == file {print $1}' "$here/assembled.sha256")
        actual=$(awk 'NR == 2 {print $1}' "$arm/$mode.sha256")
        [[ -n $expected && $actual == "$expected" ]]
    done
done
sha256sum base/{count,time} candidate/{count,time} > binaries.sha256
measure() {
    python3 -B run.py "$1" base candidate --client "${CPU:-2}" --server "${CPU:-2}" "${@:2}"
}
measure check --n 4 --dispatch single router > check.jsonl
measure cg --rep 1 > cg1.jsonl
measure cg --rep 2 --offset 1 > cg2.jsonl
measure count --rep 3 --n 32 512 > count.jsonl
measure cg --rep 3 --dispatch router > r-cg.jsonl
measure count --rep 3 --dispatch router --n 32 512 > r-count.jsonl
python3 -B gate.py cg1.jsonl cg2.jsonl count.jsonl > summary.jsonl
python3 -B gate.py cg1.jsonl cg2.jsonl count.jsonl r-cg.jsonl r-count.jsonl \
    --dispatch single router | tee both.jsonl
