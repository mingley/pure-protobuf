#!/usr/bin/env bash
# Run from a pure-protobuf checkout with third_party/protobuf, the pinned Rust, protoc and CMake.
set -euo pipefail
# Pass two revisions to compare others.
before=${1:-7926ba6b}
current=${2:-c67513d3}
here=$(cd "$(dirname "$0")" && pwd)
driver=tests/proof/codec_benchmark
run=$(mktemp -d)
printf 'Results in %s\n' "$run"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
git worktree add --detach "$run/tree-before" "$before"
git worktree add --detach "$run/tree-current" "$current"
# Both builds use the driver of the current revision.
git archive "$current" "$driver" | tar x -C "$run/tree-before"
for label in before current; do
  cargo build --locked --release --manifest-path "$run/tree-$label/$driver/Cargo.toml" --target-dir "$run/target-$label"
  cp "$run/target-$label/release/pbrs-codec-proof" "$run/$label"
done
cmake -S "$here" -B "$run/peer" -DCMAKE_BUILD_TYPE=Release
cmake --build "$run/peer" --target codec-plain codec-fast -j 2
cp "$run/peer"/codec-{plain,fast} "$run"
protoc -I "$driver" -I proto --include_imports --descriptor_set_out="$run/codec.pb" records.proto packed.proto codec_cases.proto
sha256sum "$run"/{before,current,codec-plain,codec-fast}
python3 -B "$here/compare.py" run "$run" "$run/samples.csv" --blocks 8
python3 -B "$here/compare.py" table "$run/samples.csv"
