#!/usr/bin/env bash
# Run from repo root. Requires kernel-packed/replay.sh prerequisites.
set -euo pipefail
: "${CPU:?set a quiet logical core}"
trial=$(cd "$(dirname "$0")" && pwd)
export trial
export d="$PWD/docs/evidence/kernel-packed" W
W=$(mktemp -d)
# Use ENCODER_REV=df47328d to compare the earlier inline writer instead.
encoder=${ENCODER_REV:-054038557d79ff9e603b42d9892bad0fef7a1b68}
git show "$encoder:src/runtime/encode.rs" >"$W/encode.rs"
export PYTHONPATH="$W" CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$W/target"
sed -n '1,/^done$/p' "$d/replay.sh" |
    sed -e 's@^src=.*@src=$d@' -e 's@^work=.*@work=$W@' \
        -e 's@cp src/runtime/encode.rs "$work/arm/src/runtime/"@cp "$W/encode.rs" "$work/arm/src/runtime/"@' \
        -e 's/^ref=.*/ref=c1637bccf34338f8907bb07937c2f8c1c10655c4/' |
    bash
python3 -B - "$W" <<'PY'
from pathlib import Path
import json
import sys
def load(role):
    rows = [json.loads(s) for s in (Path(sys.argv[1])/(role+".jsonl")).read_text().splitlines()]
    usage = {(r["case"], r["op"]):(r["requests"],r["bytes"],r["frees"]) for r in rows}
    assert len(rows) == len(usage) == 144
    return usage
before, after = load("base"), load("final")
assert before.keys() == after.keys()
for key in before:
    assert all(a <= b for a, b in zip(after[key], before[key])), key
PY
gcc -O3 -std=c11 -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$d/upb-write/peer.c" "$UPB_LIBRARY" -lm -o "$W/peer"
for src in "$W"/data/*; do "$W/peer" "$W/desc" "$src" 0; done
PYTHONPATH="$d" python3 -B "$trial/extra.py" "$W/extra"
bash "$trial/extra.sh" >"$W/extra.txt"
awk '$2=="base" {r=$3;b=$4;f=$5;next} $3>r || $4>b || $5>f {exit 1}' "$W/extra.txt"
for role in base final; do
    if [[ $role = base ]]; then
        git show c1637bccf34338f8907bb07937c2f8c1c10655c4:src/runtime/encode.rs >"$W/arm/src/runtime/encode.rs"
    else
        cp "$W/encode.rs" "$W/arm/src/runtime/"
    fi
    sed -n '1,/^use generated::/p' "$d/probe.rs" |
        sed '/^use std::hint::black_box;/d' >"$W/probe/src/main.rs"
    cat "$trial/edit.rs" >>"$W/probe/src/main.rs"
    cargo build --release --locked --offline --manifest-path "$W/probe/Cargo.toml"
    mkdir "$W/$role/mutated"
    "$CARGO_TARGET_DIR/release/kernel-packed" "$W/data/mixed-256" "$W/$role/mutated"
    for input in "$W/$role/mutated/"*; do "$W/peer" "$W/desc" "$input" 0; done
    for mode in control upb-write/write; do
        sed '/^fn main()/,$d' "$d/probe.rs" > "$W/probe/src/main.rs"
        cat "$d/$mode.rs" >>"$W/probe/src/main.rs"
        cargo build --release --locked --offline --manifest-path "$W/probe/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$W/$role/$(basename "$mode")"
    done
    mv "$W/$role/write" "$W/$role/pbrs"
    for src in "$W"/data/*; do "$W/$role/pbrs" "$src" 0; done
done
diff -r "$W/base/mutated" "$W/final/mutated"
if [[ ${1:-} = --verify ]]; then
    echo "Verified Rust heap and wire controls plus C upb wire checks."
    exit
fi
sed 's/1024, 4096/512, 4096/' "$d/control.py" >"$W/short.py"
sed 's/("empty", "scalar", "long-pair", "small-long-pair")/("mixed-1", "mixed-256")/' "$W/short.py" >"$W/dense.py"
taskset -c "$CPU" python3 -B "$trial/tiny.py" "$W" >"$W/tiny.jsonl"
python3 -B "$trial/tiny.py" --report "$W/tiny.jsonl"
taskset -c "$CPU" python3 -B "$W/dense.py" "$W" >"$W/dense.jsonl"
taskset -c "$CPU" python3 -B "$W/short.py" "$W" >"$W/controls.jsonl"
for n in 1 2 3 4; do
    taskset -c "$CPU" python3 -B "$d/timing.py" "$W" final 8 >>"$W/timing.jsonl"
done
sed 's/len(matches) == 8/len(matches) == 32/' "$d/summary.py" >"$W/summary32.py"
python3 -B "$W/summary32.py" "$W" >"$W/results.jsonl"
for role in final base; do
    ln -sf "$W/$role/pbrs" "$W/pbrs"
    taskset -c "$CPU" python3 -B "$d/upb-write/peer.py" "$W" >"$W/$role-peer.jsonl"
    python3 -B "$d/upb-write/peer.py" --report "$W/$role-peer.jsonl"
done
taskset -c "$CPU" python3 -B "$trial/small.py" "$W" >"$W/small.jsonl"
python3 -B "$trial/small.py" --report "$W/small.jsonl"
