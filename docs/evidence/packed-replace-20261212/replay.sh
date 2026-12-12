#!/usr/bin/env bash
# No arguments rechecks the saved data. A new directory opts into fresh builds.
set -euo pipefail
evidence=$(cd "$(dirname "$0")" && pwd)
rev=51e6084639b341bf9440d63a2a7d7762bbbc2c66
previous="$evidence/../packed-cache-20261212"
prefix="$evidence/../writer-prefix-20261212"
large="$evidence/../packed-direct-20261212"
driver="$evidence/../packed-sibling-20261212"
old="$evidence/../packed-empty-20261212"
here="$evidence/../packed-fixed-20261212"
meter="$evidence/../kernel-upb-lifecycle-20261207/message-reuse/probe.rs"

baseline() {
    python3 -B - "$old" "$@" <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, sys.argv[1])
import comparison

comparison.LABELS = ("base", "prost")
path = Path(sys.argv[2])
if sys.argv[3:] == ["--capture"]:
    comparison.capture(path)
comparison.report(path)
PY
}

if [[ $# == 0 ]]; then
    python3 -B "$evidence/measure.py" "$evidence/replace.json"
    python3 -B "$evidence/calls.py" "$evidence/calls.json"
    python3 -B "$previous/cycles.py" "$evidence/cycles.json"
    python3 -B "$previous/allocations.py" "$evidence/allocations.json"
    baseline "$evidence/baseline.json"
    for f in controls msrv; do
        python3 -B "$driver/probe.py" "$evidence/$f.json" --controls
    done
    for f in paired long; do
        python3 -B "$prefix/writes.py" "$evidence/$f.json"
    done
    python3 -B "$large/measure.py" "$evidence/large.csv.gz" | python3 -B -c '
import json, sys
from pathlib import Path
from statistics import median

evidence = Path(sys.argv[1])
for name in ("paired", "long"):
    data = json.loads((evidence / (name + ".json")).read_text())["timings"]
    slower = [case for case, runs in data.items()
              if median(a[0] / b[0] for a, b in zip(runs["base"], runs["trial"], strict=True)) < 1/1.02]
    print(name, "CPU losses over 2%", len(slower), "of", len(data), *slower)
large = json.load(sys.stdin)["results"]
for allocator in ("default", "heap"):
    rows = [r for r in large if r["allocator"] == allocator]
    slower = sum(r["cpu_us"]["base_over_trial"] < 1/1.02 for r in rows)
    print(allocator, "CPU losses over 2%", slower, "of", len(rows))
' "$evidence"
    exit 0
fi

repo=$(git -C "$evidence" rev-parse --show-toplevel)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-{cache,sibling,empty,fixed,direct}-20261212 \
    docs/evidence/writer-prefix-20261212 docs/evidence/kernel-upb-lifecycle-20261207/message-reuse/probe.rs
build=${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}
export PATH="$build:$PATH"
test "$("$build/protoc" --version)" = "libprotoc 35.1"
source <(sed -n '/^mkdir -- /,/^patch .*siblings.patch/p' "$driver/replay.sh")
patch --batch --fuzz=0 -p1 < "$prefix/prefix.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
source <(sed -n '/^build_consumer() {$/,/^}/p' "$driver/replay.sh")
source <(sed -n '/^build_cycle() {$/,/^}/p' "$previous/replay.sh")

if [[ ${2:-} == --msrv ]]; then
    for version in base trial; do
        if [[ $version == trial ]]; then
            patch --batch --fuzz=0 -d base -p1 < "$evidence/direct.patch"
        fi
        cargo +1.85.0 build --release --locked --manifest-path "$crate/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$version.cpu"
        "./$version.cpu" check
    done
    python3 -B "$driver/probe.py" msrv.json --controls --capture base trial prost
    exit 0
fi

build_extra() {
    local name=$1
    local extra="$crate/src/bin"
    mkdir -p "$extra"
    {
        sed -n '/^fn cpu_ns(/,/^}/p' original.rs
        sed -n '1,/^fn built(/{ /^fn built(/d; p; }; /^fn expected(/,/^}/p' "$here/fixed.rs" |
            sed 's#../../../../bench/#../../../../../bench/#;s/Parse, Serialize/Serialize/'
        sed -n '/^#\[cfg(feature = "meter")\]/,/^fn scalars(/{ /^fn scalars(/d; p; }' \
            "$meter" | sed 's/feature = "meter"/feature = "allocations"/g'
        cat "$evidence/replace.rs"
    } > "$extra/replace.rs"
    for mode in cpu alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --bin replace --manifest-path "$crate/Cargo.toml" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/replace" "$name.replace.$mode"
    done
    rm "$extra/replace.rs"
    for peer in pbrs prost; do
        for op in copy refill move; do
            "./$name.replace.cpu" "$peer" "$op" 16 8
            if [[ $op != move ]]; then "./$name.replace.alloc" "$peer" "$op" 4096 0; fi
        done
    done
}

for version in base trial; do
    if [[ $version == trial ]]; then
        patch --batch --fuzz=0 -d base -p1 < "$evidence/direct.patch"
    fi
    build_consumer "$version"
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$version.cg" \
        "./$version.cpu" pbrs built fresh reuse 16 4096
    if [[ $version == base ]]; then baseline baseline.json --capture; fi
    build_extra "$version"
    evidence="$previous" build_cycle "$version"
done

python3 -B "$driver/probe.py" controls.json --controls --capture base trial prost
python3 -B "$evidence/measure.py" replace.json --capture
python3 -B "$evidence/calls.py" calls.json --capture
python3 -B "$previous/cycles.py" cycles.json --capture paired
python3 -B "$previous/allocations.py" allocations.json --capture cycles.json
python3 -B "$prefix/writes.py" paired.json --capture paired
python3 -B "$prefix/writes.py" long.json --capture long
python3 -B "$large/measure.py" --run large.csv.gz > large.json
