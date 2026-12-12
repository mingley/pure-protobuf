#!/usr/bin/env bash
# Show saved results offline, or build the two exact revisions in a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    exec python3 -B "$study/study.py"
fi
if [[ $# != 1 ]]; then echo 'usage: bash replay.sh [NEW_DIRECTORY]' >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
ref="$study/../reflection-person-20261207"
loader="$study/../descriptor-cache-20261212"
base=2f7802aa23351c6e5c154afb351c597d9759f96d
trial=134154baa56b8bad2a1195a98e545ceead26200c
git -C "$repo" diff --quiet "$base" -- docs/evidence/descriptor-cache-20261212/{load.rs,loads.py,report.py} \
    docs/evidence/reflection-person-20261207/{consumer.toml,consumer.lock,pool-reuse/{meter.rs,pool_paths.rs}} \
    docs/evidence/packed-conversion-20261212/flame.py
test "$(protoc --version)" = 'libprotoc 35.1'
include=${PROTOBUF_INCLUDE:-"$(dirname "$(command -v protoc)")/../include"}
include=$(cd "$include" && pwd)
mkdir -- "$1"
cd -- "$1"
git -C "$repo" show "$base:proto/person.proto" > person.proto
for schema in person google/protobuf/api google/protobuf/descriptor; do
    name=${schema##*/}
    protoc -I. -I"$include" --include_imports --descriptor_set_out="$name.fds" "$schema.proto"
    protoc -I. -I"$include" --include_imports --include_source_info --descriptor_set_out="$name-src.fds" "$schema.proto"
done
sha256sum -c <<'HASHES'
7261d48bab7ede46881207c27af2bdd2573c2f76ad3b69176a0a33a3fa363507  api-src.fds
8029595e80e2c021413d691d9d85024c118966e965c64ed3655669753a61786d  api.fds
fce0fa338bab353e168f1e845982689875fd65e9e9ce61acf561e6f4d0956606  descriptor-src.fds
26d43ee17d953d2064c50b1331f852eb13d96181b7ec4d91c73ec42671a1a67f  descriptor.fds
199badd43adafb624c0a5cb64a300a87f62c2f5000f37c165a7c1613b98fed27  person-src.fds
76ecf4e9c3f72b21efcc20613cd1241e11008b97a1610e4098c2c405606260e0  person.fds
HASHES
mkdir -p probe/src/bin probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
{
    cat "$loader/load.rs"
    sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" | sed '1i#[cfg(not(feature = "measure-alloc"))]'
} > probe/src/main.rs
sed 's/pbrs_codec_proof::main/reflection_screen::main/g;s/fresh packed setter and first write, 16 words/descriptor.proto with source info, fresh pools/;s/reused output, 4096 iterations/4 collision loads/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py

export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for label in base trial; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin | tar -x -C probe/pbrs-0.2.4
    touch probe/pbrs-0.2.4/src/dynamic.rs
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen
    cp target/release/reflection-screen "$label.cpu"
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen --features measure-alloc
    cp target/release/reflection-screen "$label.alloc"
    python3 -B "$study/study.py" profile "$label"
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no --separate-callers=12 \
        --callgrind-out-file="$label.cg" "./$label.cpu" descriptor-src.fds google.protobuf.FileDescriptorSet collision 4
    python3 -B flame.py "$label.cg"
    unlink "$label.alloc"
done
cp "$study/verify.rs" "$study/latency.rs" probe/src/bin/
cargo run --locked --release --manifest-path probe/Cargo.toml --bin verify
cargo build --locked --release --manifest-path probe/Cargo.toml --bin latency
python3 -B "$study/study.py" capture
