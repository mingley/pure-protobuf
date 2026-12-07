#!/usr/bin/env bash
set -euo pipefail
evidence=$(cd -- "$(dirname -- "$0")" && pwd)
repo=${1:?pass the absolute pure-protobuf repository path}
out=${2:?pass an unused output directory}
mkdir -- "$out"
out=$(cd "$out" && pwd)
src="$out/src"
mkdir "$src"
git -C "$repo" archive 715f3b0c9f195e07fa757053d59ca8fb498694da \
    Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark \
    | tar -x -C "$src"
cd "$src"
proof=tests/proof/codec_benchmark
cp "$evidence/driver.rs" "$proof/src/main.rs"
cat >>"$proof/Cargo.toml" <<'TOML'

[[bin]]
name = "pbrs-packed-setter-screen"
path = "src/main.rs"
TOML
export CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/target}"
for variant in base candidate; do
    if [[ $variant == candidate ]]; then git apply "$evidence/candidate.patch"; fi
    cargo build --locked --release -j1 --manifest-path "$proof/Cargo.toml" --bin pbrs-packed-setter-screen
    cp "$CARGO_TARGET_DIR/release/pbrs-packed-setter-screen" "$out/$variant.bin"
    if [[ $variant == candidate ]]; then addr=0x18d90; else addr=0x18c80; fi
    cargo rustc --locked --release -j1 --manifest-path "$proof/Cargo.toml" --bin pbrs-packed-setter-screen -- -C "link-arg=-Wl,--section-start=.text=$addr"
    cp "$CARGO_TARGET_DIR/release/pbrs-packed-setter-screen" "$out/$variant-offset.bin"
done
cp "$evidence/confirm.py" "$evidence/cross.py" "$out/"
cd "$out"
python3 -B confirm.py | tee confirm-results.txt
python3 -B cross.py | tee cross-results.txt
