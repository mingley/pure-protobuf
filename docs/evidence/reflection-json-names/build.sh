#!/usr/bin/env bash
# Use distinct feature graphs. Native enables serde_json arbitrary_precision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=c4f80cc23d9b12bcce4544ee972e0626a6f03dcd
after=0af156406729f703afc5d541c2cd1cacb7b5968b
git -C "$repo" diff --exit-code "$before" "$after" -- Cargo.toml build.rs src vendor/google \
    pbrs-grpc/proto/grpc_testing_test.fds ':!src/dynamic.rs'
mkdir -- "${1:?pass a new scratch directory}"
cd "$1"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -p probe/src probe/examples probe/pbrs-0.2.4
git -C "$repo" archive "$before" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
cp probe/pbrs-0.2.4/vendor/google/conformance_fds.bin google.fds
head -c 31431 google.fds > legacy.fds
echo 'e9c9c4051981e478bd6983ad52f4cdc1272fc4d7f4750717ac29b33d625d8763  legacy.fds' | sha256sum -c -
git -C "$repo" show "$before:pbrs-grpc/proto/grpc_testing_test.fds" > grpc.fds
cp "$here/consumer.toml" probe/Cargo.toml
cp "$here/consumer.lock" probe/Cargo.lock
cp "$here/cases.txt" .
cp "$here/json.rs" probe/src/main.rs
proof() { git -C "$repo" show "$after:docs/evidence/$1"; }
proof reflection-person-20261207/pool-reuse/meter.rs > probe/src/meter.rs
proof reflection-short-read/mixed.rs |
    sed -n '/^#\[inline(never)\]$/,/^fn main() {/p' | sed '$d' >> probe/src/main.rs
proof reflection-field-maps/index.rs > probe/examples/index.rs
proof reflection-person-20261207/pool-reuse/pool_paths.rs |
    sed -n '/^fn clock() -> u64 {/,/^}/p' | sed '1i#[cfg(not(feature = "measure-alloc"))]' > clock.rs
for file in probe/src/main.rs probe/examples/index.rs; do cat clock.rs >> "$file"; done
proof packed-conversion-20261212/flame.py |
    sed 's/pbrs_codec_proof::main/json_names::batch/g;s/fresh packed setter and first write, 16 words/read with 16 unknown keys/;s/reused output, 4096 iterations and warm-up/256 iterations/;s/up to 12/up to 32/;s/360/780/;s/358 -/778 -/' > flame.py

for side in before after peer; do
    mkdir "$side"
    if [[ $side == peer ]]; then
        feature=peer
        extra=()
    else
        feature=native
        extra=(--example index)
        source=$before
        if [[ $side == after ]]; then source=$after; fi
        git -C "$repo" show "$source:src/dynamic.rs" > probe/pbrs-0.2.4/src/dynamic.rs
        git -C "$repo" show "$source:src/dynamic.rs" | cmp - probe/pbrs-0.2.4/src/dynamic.rs
        echo "$source" > "$side/source"
    fi
    for binary in clocked metered; do
        features=$feature
        if [[ $binary == metered ]]; then features+=,measure-alloc; fi
        cargo build --locked --release --manifest-path probe/Cargo.toml --bin json-names \
            "${extra[@]}" --features "$features"
        cp target/release/json-names "$side/$binary"
        if [[ $side != peer ]]; then cp target/release/examples/index "$side/index-$binary"; fi
        "$side/$binary" check forward > "$side/$binary.check"
    done
    cmp "$side/clocked.check" "$side/metered.check"
done
cmp before/clocked.check after/clocked.check
python3 -B "$here/capture.py"
python3 -B "$here/results.py" --folder "$PWD"
