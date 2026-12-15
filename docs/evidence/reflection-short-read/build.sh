#!/usr/bin/env bash
# Use the same consumer, dependencies, allocator, clock and wire data as the 17 reads.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=ac45cd913d978b866dd717feec9c18e589d899d8
source=${2:?pass the source revision}
test "$(git -C "$repo" rev-parse "$source")" = "$source"
git -C "$repo" diff --exit-code "$base" "$source" -- Cargo.toml build.rs vendor/google src ':!src/dynamic.rs' ':!src/table.rs'
test "$(protoc --version)" = "libprotoc 35.1"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -p "${1:?pass a scratch directory}"
cd "$1"
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p probe/src probe/pbrs-0.2.4
git -C "$repo" archive "$source" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
touch probe/pbrs-0.2.4/src/{dynamic,table}.rs
shared=docs/evidence/reflection-person-20261207
packed=docs/evidence/reflection-packed-20261213
git -C "$repo" show "$base:$shared/consumer.toml" > probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
git -C "$repo" show "$base:$shared/consumer.lock" > probe/Cargo.lock
git -C "$repo" show "$base:$shared/pool-reuse/meter.rs" > probe/src/meter.rs
git -C "$repo" show "$base:$packed/cases.proto" > cases.proto
git -C "$repo" show "$base:$packed/cases.py" | python3 -B -
python3 -B "$here/../reflection-packed-read/inputs.py"
python3 -B - <<'PY'
from pathlib import Path
header, body = Path("cases.proto").read_text().split("message Samples {")
message = "message Samples {" + body
Path("mix.proto").write_text(header + "".join(
    message.replace("Samples", "Type" + str(i)) for i in range(64)))
PY
protoc --descriptor_set_out=mix.fds mix.proto
cp "$here/mixed.rs" probe/src/main.rs
git -C "$repo" show "$base:$shared/pool-reuse/pool_paths.rs" |
    sed -n '/^fn clock() -> u64 {/,/^}/p' | sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
git -C "$repo" show "$base:docs/evidence/packed-conversion-20261212/flame.py" |
    sed 's/pbrs_codec_proof::main/reflection_screen::batch/g;s/fresh packed setter and first write, 16 words/one packed ID, alternating 8 descriptors/;s/reused output, 4096 iterations and warm-up/256 iterations/;s/up to 12/up to 32/;s/360/780/;s/358 -/778 -/' > flame.py
for binary in clocked metered; do
    features=()
    if [[ "$binary" = metered ]]; then features=(--features measure-alloc); fi
    cargo build --locked --release --manifest-path probe/Cargo.toml "${features[@]}"
    cp target/release/reflection-screen "$source-$binary"
done
