#!/usr/bin/env bash
set -euo pipefail
driver=$(cd "$(dirname "$0")" && pwd)
old=$(cd "$driver/../packed-empty-20261212" && pwd)
here=$(cd "$driver/../packed-fixed-20261212" && pwd)
repo=$(git -C "$driver" rev-parse --show-toplevel)
rev=b002d16435239c27487912289eb2bcdcafda7729
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-fixed-20261212/{replay.sh,fixed.rs} \
    docs/evidence/packed-direct-20261212/controls.py \
    docs/evidence/packed-empty-20261212/{screen.py,small.rs,comparison.py}
mkdir -- "${1:?pass a new directory}"
cd -- "$1"
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
entry="$crate/src/main.rs"
sed -i '/^fn main() {$/a\    if std::env::args().nth(1).as_deref() == Some("small") { return small(\&std::env::args().skip(2).collect::<Vec<_>>()); }' "$entry"
cp "$old/small.rs" .
patch --batch --fuzz=0 -p1 < "$driver/siblings.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
build_consumer() {
    local name=$1
    source <(sed -n '/^for mode in cpu alloc/,/^protoc .*--decode=/p' "$here/replay.sh")
    for mode in cpu alloc; do
        mv "fixed.$mode" "$name.$mode"
        for peer in pbrs prost; do
            for case in empty cleared cold one wide mixed edit edit-mixed kept edit-kept; do
                for sink in reuse owned; do
                    "./$name.$mode" small "$peer" "$case" "$sink" 2 >/dev/null
                done
            done
        done
    done
}
build_consumer base
python3 -B "$driver/probe.py" baseline.json --capture base prost --rounds 8 --batches 1400
python3 -B "$driver/functions.py" --run functions.json
patch --batch --fuzz=0 -d base -p1 < "$driver/wide.patch"
build_consumer trial
python3 -B "$driver/probe.py" paired.json --capture base trial prost
python3 -B "$driver/probe.py" controls.json --controls --capture base trial prost
python3 -B "$driver/probe.py" long.json --capture base trial --rounds 16 --batches 10000 --reuse paired.json
for version in base trial; do
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$version.cg" \
        "./$version.cpu" small pbrs edit-kept reuse 8
done
mkdir -p "$crate/tests"
git -C "$repo" show e7386051612d9f4bc109821125c0dfe3e7a29d8f:tests/runtime.rs > "$crate/tests/runtime.rs"
cargo test --release --locked --manifest-path "$crate/Cargo.toml" --test runtime
# Measure the discard and refill recipe on the original shipping runtime.
git -C "$repo" show "$rev:src/packed.rs" > base/src/packed.rs
mkdir -p "$crate/src/bin"
{
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn cpu_ns(/{ /^fn cpu_ns(/d; p; }' original.rs
    cat "$driver/discard.rs"
} > "$crate/src/bin/discard.rs"
cargo run --release --locked --manifest-path "$crate/Cargo.toml" --features allocations --bin discard > discard.csv
