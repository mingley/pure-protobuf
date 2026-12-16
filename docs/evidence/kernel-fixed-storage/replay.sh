#!/usr/bin/env bash
# Run from repo root. Requires kernel-packed/replay.sh prerequisites.
set -euo pipefail
: "${CPU:?set a quiet logical core}"
export trial=$(cd "$(dirname "$0")" && pwd)
export d="$PWD/docs/evidence/kernel-packed" W
W=$(mktemp -d)
export PYTHONPATH="$W" CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$W/target"
sed -n '1,/^done$/p' "$d/replay.sh" |
    sed -e 's@^src=.*@src=$d@' -e 's@^work=.*@work=$W@' \
        -e 's@cp src/runtime/encode.rs "$work/arm/src/runtime/"@patch -s -d "$work/arm" -p1 < "$trial/candidate.patch"@' \
        -e 's/^ref=.*/ref=d42169f4647127eea87e0ec180610470aba4e222/' |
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
assert load("base") == load("final")
PY
gcc -O3 -std=c11 -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$d/upb-write/peer.c" "$UPB_LIBRARY" -lm -o "$W/peer"
for src in "$W"/data/*; do "$W/peer" "$W/desc" "$src" 0; done
for role in base final; do
    if [[ $role = base ]]; then
        git show d42169f4647127eea87e0ec180610470aba4e222:src/runtime/encode.rs >"$W/arm/src/runtime/encode.rs"
    else
        patch -s -d "$W/arm" -p1 < "$trial/candidate.patch"
    fi
    for mode in control upb-write/write; do
        sed '/^fn main()/,$d' "$d/probe.rs" > "$W/probe/src/main.rs"
        cat "$d/$mode.rs" >>"$W/probe/src/main.rs"
        cargo build --release --locked --offline --manifest-path "$W/probe/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$W/$role/$(basename "$mode")"
    done
    for src in "$W"/data/*; do "$W/$role/write" "$src" 0; done
done
if [[ ${1:-} = --verify ]]; then
    echo "Verified Rust heap and wire controls plus C upb wire checks."
    exit
fi
sed 's/1024, 4096/512, 4096/' "$d/control.py" >"$W/short.py"
sed 's/("empty", "scalar", "long-pair", "small-long-pair")/("mixed-1", "mixed-256")/' "$W/short.py" >"$W/dense.py"
taskset -c "$CPU" python3 -B "$W/dense.py" "$W" >"$W/dense.jsonl"
taskset -c "$CPU" python3 -B "$W/short.py" "$W" >"$W/controls.jsonl"
for n in 1 2 3 4; do
    taskset -c "$CPU" python3 -B "$d/timing.py" "$W" final 8 >>"$W/timing.jsonl"
done
sed 's/len(matches) == 8/len(matches) == 32/' "$d/summary.py" >"$W/summary32.py"
python3 -B "$W/summary32.py" "$W" >"$W/results.jsonl"
for role in final base; do
    ln -sf "$W/$role/write" "$W/pbrs"
    taskset -c "$CPU" python3 -B "$d/upb-write/peer.py" "$W" >"$W/$role-peer.jsonl"
    python3 -B "$d/upb-write/peer.py" --report "$W/$role-peer.jsonl"
done
