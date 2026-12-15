#!/usr/bin/env bash
# Use distinct feature graphs. Native enables serde_json arbitrary_precision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
before=1d232a6ef5681e4348efe374b1653f8c8c9a7490
after=59acf04910ae37b75d967bcca1d5762a89a994ed
flags=()
if [[ ${2:-} == --trial ]]; then
    after=fffe90cc8bc5493553e586dee23199e26c0ccf29
    flags=(--trial)
elif [[ ${2:-} == --alias ]]; then
    after=0763b1e9b0028a1f30428b34acd050a94435bf21
    flags=(--alias)
fi
git -C "$repo" diff --exit-code "$before" "$after" -- Cargo.toml build.rs src vendor/google \
    pbrs-grpc/proto/grpc_testing_test.fds ':!src/json.rs'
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
# Keep the original consumer and add twelve field-order controls.
prior=docs/evidence/reflection-json-names
git -C "$repo" archive "$before" "$prior" docs/evidence/reflection-short-read/results.py | tar -xf -
cp "$prior/consumer.toml" probe/Cargo.toml
cp "$prior/consumer.lock" probe/Cargo.lock
cp "$prior/cases.txt" .
test "$(protoc --version)" = "libprotoc 35.1"
python3 -B "$here/controls.py"
cat "$prior/cases.txt" "$here/controls.txt" | cmp - cases.txt
cp "$prior/json.rs" probe/src/main.rs
proof() { git -C "$repo" show "$before:docs/evidence/$1"; }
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
        # Start the other feature graph with an empty scratch target.
        cargo clean --release --target-dir "$CARGO_TARGET_DIR" --manifest-path probe/Cargo.toml
        feature=peer
        extra=()
    else
        feature=native
        extra=(--example index)
        source=$before
        if [[ $side == after ]]; then source=$after; fi
        git -C "$repo" show "$source:src/json.rs" > probe/pbrs-0.2.4/src/json.rs
        git -C "$repo" show "$source:src/json.rs" | cmp - probe/pbrs-0.2.4/src/json.rs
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
python3 -B "$prior/capture.py"
python3 -B "$here/results.py" --folder "$PWD" "${flags[@]}"
