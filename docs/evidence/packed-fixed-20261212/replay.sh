#!/usr/bin/env bash
# Run only in a new directory, from a checkout containing the pinned base.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
rev=fe801e946dcb4f86c56c88c043fecc24601c488b
mkdir -- "${1:?pass a new output directory}"
cd -- "$1"
mkdir base
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/frontend_corpus/proto/protobuf/google/protobuf \
    tests/proof/codec_benchmark bench/src/peer_gen/prost14_tat.rs | tar -x -C base
crate=base/tests/proof/codec_benchmark
# Use the checked-in TestAllTypesProto3 peers in place of generating other schemas.
mv "$crate/build.rs" unused.rs
sed -i '/^\[build-dependencies\]/,/^prost-build =/cprost-types = "=0.14.4"' "$crate/Cargo.toml"
cp "$crate/Cargo.lock" original.lock
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1
cargo tree --manifest-path "$crate/Cargo.toml" --depth 0
python3 - "$crate/Cargo.lock" <<'PY'
import sys, tomllib
def registry(path):
    with open(path, "rb") as file:
        return {(p["name"], p["version"], p["source"], p["checksum"])
                for p in tomllib.load(file)["package"] if "source" in p}
if not registry(sys.argv[1]) <= registry("original.lock"):
    sys.exit("unexpected change to locked registry packages")
PY
mv "$crate/src/main.rs" original.rs
{
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/d; p; }' original.rs
    cat "$here/fixed.rs"
} > "$crate/src/main.rs"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "fixed.$mode"
done
./fixed.cpu check
./fixed.alloc check
proto=google/protobuf/test_messages_proto3.proto
schema="$PWD/base/tests/frontend_corpus/proto/protobuf"
echo "c3c6fd3959fe767f00c19bcb79e71bc4ca2b51769b7f49a14b24e9b24e152873  $schema/$proto" | sha256sum -c -
message=protobuf_test_messages.proto3.TestAllTypesProto3
printf 'packed_fixed32: %s\n' 0 1 2 3 > four.txt
protoc -I "$schema" --encode="$message" "$proto" < four.txt | cmp - four.bin
protoc -I "$schema" --decode="$message" "$proto" < four.bin | cmp - four.txt
python3 -B "$here/compare.py" --run samples.csv
python3 -B "$here/compare.py" --run --heap heap.csv
python3 -B "$here/compare.py" --json samples.csv > samples.json
python3 -B "$here/compare.py" --json --heap heap.csv > heap.json

# Run the guide as a separate binary against the same pbrs build.
mkdir -p "$crate/src/bin"
sed -n '/^```rust$/,/^```$/{ /^```/d; p; }' "$here/README.md" > "$crate/src/bin/guide.rs"
cargo run --release --locked --manifest-path "$crate/Cargo.toml" --bin guide
