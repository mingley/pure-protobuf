#!/usr/bin/env bash
# Reuse the checked TestAllTypesProto3 consumer, clocks and locked peer.
set -euo pipefail
evidence=$(cd "$(dirname "$0")" && pwd)
rev=fef4e3a1d143b6be68c2ff69c7a0b85d296fc3cb
prefix=$(cd "$evidence/../writer-prefix-20261212" && pwd)
large=$(cd "$evidence/../packed-direct-20261212" && pwd)
driver=$(cd "$evidence/../packed-sibling-20261212" && pwd)
old=$(cd "$evidence/../packed-empty-20261212" && pwd)
here=$(cd "$evidence/../packed-fixed-20261212" && pwd)
if [[ $# == 0 ]]; then
    for f in initial-cycles cycles; do
        python3 -B "$evidence/cycles.py" "$evidence/$f.json"
    done
    python3 -B "$evidence/allocations.py" "$evidence/allocations.json"
    for f in baseline paired long; do
        python3 -B "$prefix/writes.py" "$evidence/$f.json"
    done
    python3 -B "$driver/probe.py" "$evidence/controls.json" --controls
    python3 -B "$large/measure.py" "$evidence/large.csv.gz"
    exit 0
fi
repo=$(git -C "$evidence" rev-parse --show-toplevel)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-{sibling,empty,fixed,direct}-20261212 docs/evidence/writer-prefix-20261212
build=${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}
export PATH="$build:$PATH"
test "$("$build/protoc" --version)" = "libprotoc 35.1"
source <(sed -n '/^mkdir -- /,/^patch .*siblings.patch/p' "$driver/replay.sh")
patch --batch --fuzz=0 -p1 < "$prefix/prefix.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
source <(sed -n '/^build_consumer() {$/,/^}/p' "$driver/replay.sh")

build_cycle() {
    local side=$1
    local extra="$crate/src/bin"
    mkdir -p "$extra"
    {
        sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/d; p; }' original.rs
        sed -n '1,/^fn built(/{ /^fn built(/d; p; }; /^fn expected(/,/^}/p; /^#\[derive(Default)\]/,/^fn run<M>(/{ /^fn run<M>(/d; p; }' "$here/fixed.rs" |
            sed 's#../../../../bench/#../../../../../bench/#;s/Parse, Serialize/Serialize/'
        cat "$evidence/cycle.rs"
    } > "$extra/cycle.rs"
    for mode in cpu alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --bin cycle --manifest-path "$crate/Cargo.toml" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/cycle" "$side.cycle.$mode"
    done
    rm "$extra/cycle.rs"
}

profile() {
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$1.cg" \
        "./$1.cpu" pbrs built repeat reuse 256 4096
}

build_consumer base
profile base
python3 -B "$prefix/writes.py" baseline.json --capture baseline
build_cycle base
python3 -B "$evidence/cycles.py" initial-cycles.json --capture baseline
python3 -B - "$old" <<'PY'
from pathlib import Path
import sys

sys.path.insert(0, sys.argv[1])
import comparison

comparison.LABELS = ("base", "prost")
comparison.capture(Path("initial.json"))
comparison.report(Path("initial.json"))
PY

patch --batch --fuzz=0 -d base -p1 < "$evidence/cache.patch"
build_consumer trial
build_cycle trial
python3 -B "$evidence/cycles.py" cycles.json --capture paired
profile trial
python3 -B "$driver/probe.py" controls.json --controls --capture base trial prost
python3 -B "$prefix/writes.py" paired.json --capture paired
python3 -B "$prefix/writes.py" long.json --capture long
python3 -B "$large/measure.py" --run large.csv.gz > large.json
python3 -B "$evidence/allocations.py" allocations.json --capture cycles.json
