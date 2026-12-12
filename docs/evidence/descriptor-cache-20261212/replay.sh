#!/usr/bin/env bash
# With no argument, check the archived results offline.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    python3 -B "$study/report.py" "$study"
    python3 -B "$study/first.py" "$study/first.json"
    exit 0
fi
if [[ $# != 1 ]]; then echo 'usage: bash replay.sh [NEW_DIRECTORY]' >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
ref="$study/../reflection-person-20261207"
base=5960aed0cd7d57f6c86527579b34e1f95adcda1c
trial=d90ac6f2e1b8bcdef765db14421fe9257d35ca2b
git -C "$repo" diff --quiet "$base" -- docs/evidence/reflection-person-20261207/{consumer.toml,consumer.lock,src/main.rs,pool-reuse/{meter.rs,pool_paths.rs}} \
    docs/evidence/packed-conversion-20261212/flame.py
test "$(protoc --version)" = 'libprotoc 35.1'
include=${PROTOBUF_INCLUDE:-"$(dirname "$(command -v protoc)")/../include"}
include=$(cd "$include" && pwd)
mkdir -- "$1"
cd -- "$1"
git -C "$repo" show "$base:proto/person.proto" > person.proto
git -C "$repo" show "$base:tests/fixtures/json_nested_descriptors.fds" > nested.fds
protoc -I. --descriptor_set_out=person.fds person.proto
protoc -I"$include" --include_imports --descriptor_set_out=lean.fds google/protobuf/descriptor.proto
protoc -I"$include" --include_imports --include_source_info --descriptor_set_out=descriptor.fds google/protobuf/descriptor.proto
sha256sum -c <<'HASHES'
76ecf4e9c3f72b21efcc20613cd1241e11008b97a1610e4098c2c405606260e0  person.fds
45bf956cec06a9d09bf8e47b7b1c42b3d8637eb23f6c09abaef362f08c6f0817  nested.fds
26d43ee17d953d2064c50b1331f852eb13d96181b7ec4d91c73ec42671a1a67f  lean.fds
fce0fa338bab353e168f1e845982689875fd65e9e9ce61acf561e6f4d0956606  descriptor.fds
HASHES
mkdir -p probe/src probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
{
    cat "$study/load.rs"
    sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" | sed '1i#[cfg(not(feature = "measure-alloc"))]'
} > probe/src/main.rs
sed 's/pbrs_codec_proof::main/reflection_screen::main/g;s/fresh packed setter and first write, 16 words/descriptor.proto cached pool, 13578 bytes/;s/reused output, 4096 iterations/256 lookups/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py

export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for label in base trial; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin | tar -x -C probe/pbrs-0.2.4
    # An archive can restore identical mtimes in shallow checkouts.
    touch probe/pbrs-0.2.4/src/dynamic.rs
    cargo build --locked --release --manifest-path probe/Cargo.toml
    cp target/release/reflection-screen "$label.cpu"
    cargo build --locked --release --manifest-path probe/Cargo.toml --features measure-alloc
    cp target/release/reflection-screen "$label.alloc"
    python3 -B "$study/loads.py" "$label"
    python3 -B flame.py "$label.cg"
done
mkdir probe/src/bin
cp "$ref/src/main.rs" probe/src/bin/check.rs
cargo run --locked --release --manifest-path probe/Cargo.toml --bin check -- person.fds pbrs verify
python3 -B "$study/report.py" --capture
python3 -B "$study/first.py" first.json --capture
