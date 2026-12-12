#!/usr/bin/env bash
set -euo pipefail
driver=$(cd "$(dirname "$0")" && pwd)
here=$(cd "$driver/../packed-fixed-20261212" && pwd)
prior=$(cd "$driver/../packed-direct-20261212" && pwd)
repo=$(git -C "$driver" rev-parse --show-toplevel)
rev=ab13d39e02e9740c51178358215480cbc06bcc66
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-fixed-20261212/{replay.sh,fixed.rs} \
    docs/evidence/packed-direct-20261212/{controls.py,direct.patch}
mkdir -- "${1:?pass a new directory}"
cd -- "$1"
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
entry="$crate/src/main.rs"
sed -i '/^fn main() {$/a\    if std::env::args().nth(1).as_deref() == Some("small") { return small(\&std::env::args().skip(2).collect::<Vec<_>>()); }' "$entry"
cat "$driver/small.rs" >> "$entry"
build_consumer() {
    local name=$1
    source <(sed -n '/^for mode in cpu alloc/,/^protoc .*--decode=/p' "$here/replay.sh")
    for mode in cpu alloc; do
        mv "fixed.$mode" "$name.$mode"
        for peer in pbrs prost; do
            for case in empty cleared cold one wide mixed edit edit-mixed; do
                for sink in reuse owned; do
                    "./$name.$mode" small "$peer" "$case" "$sink" 2 >/dev/null
                done
            done
        done
    done
}
build_consumer base
python3 -B "$driver/screen.py" baseline.json --capture base --rounds 3 --batches 800
patch --batch --fuzz=0 -d base -p1 < "$driver/guard.patch"
build_consumer guard
python3 -B "$driver/screen.py" guard.json --capture base guard prost --rounds 12
python3 -B "$driver/screen.py" long.json --capture base guard --rounds 16 --batches 10000 \
    --reuse-profiles guard.json

patch --batch --fuzz=0 -d base -p1 < "$prior/direct.patch"
build_consumer both
git -C "$repo" show "$rev:src/packed.rs" > base/src/packed.rs
patch --batch --fuzz=0 -d base -p1 < "$prior/direct.patch"
build_consumer direct
git -C "$repo" show "$rev:src/packed.rs" > base/src/packed.rs
patch --batch --fuzz=0 -d base -p1 < "$driver/split.patch"
build_consumer split
python3 -B "$driver/comparison.py" --run controls.json
python3 -B "$driver/screen.py" candidates.json --capture base direct both split prost \
    --rounds 10 --reuse-profiles guard.json
python3 -B "$driver/screen.py" split-long.json --capture base split both \
    --rounds 18 --batches 10000 --reuse-profiles candidates.json

mkdir -p "$crate/tests"
git -C "$repo" show 0c021a64cc67457f1a16d56a19d8282e720c0990:tests/runtime.rs > "$crate/tests/runtime.rs"
cargo test --release --locked --manifest-path "$crate/Cargo.toml" --test runtime
for version in base guard direct both split; do
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$version.cg" \
        "./$version.cpu" small pbrs cleared reuse 8
done
