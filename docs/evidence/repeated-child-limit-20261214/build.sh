#!/usr/bin/env bash
# Start in an empty scratch directory. Reuse PK-04bl's fixture and PK-04bk's oracle.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=93d6b712ca443380efaf9ccfd9f0da3cf1cf4848
consumer=src/tests/proof/codec_benchmark
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
cat >> src/proto/codec_cases.proto <<'PROTO'
message Kid { uint32 seq = 1; string note = 2; }
message Batch {
  repeated Kid low = 1;
  bytes extra = 9;
  repeated Kid high = 48;
}
PROTO
sed -i '/^    prost_build::Config::new()/a\        .bytes([".cases.Batch.extra"])' "$consumer/build.rs"
mkdir -p "$consumer/src/bin"
{
    sed '/^fn sum(/,$d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
    sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs"
    cat "$here/../repeated-child-growth-20261214/fixture.rs.inc"
    sed -n '/^fn exercise/,$p' "$here/../repeated-child-runs-20261214/batch.rs.inc" |
        sed 's/let mut edited = sample.clone();/let mut edited = parse();/'
} > "$consumer/src/bin/field.rs"
python3 -B "$here/edits.py"
cp "$consumer/build.rs" original.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
args=(--locked --release --manifest-path "$consumer/Cargo.toml" --bin field)
for label in current cap fifth; do
    mkdir "$label"
    if [[ $label != current ]]; then
        # Modify the two generated fields in the experiment only.
        { sed '$d' original.rs; cat "$here/$label.rs.inc"; echo '}'; } > "$consumer/build.rs"
    fi
    cargo build "${args[@]}"
    cp target/release/field "$label/field.time"
    cargo build "${args[@]}" --features allocations
    cp target/release/field "$label/field.alloc"
    (
        cd "$label"
        tools="$here/../string-map-output-20261214/stacks.sh"
        sed -e 's/^for case in .*/for case in sharehighafter5 sharehighafter129; do/' \
            -e 's/pbrs rpc/pbrs parse/' -e 's/warm map output/parse and drop generated batch/' \
            "$tools" > stacks.sh
        bash -c 'source stacks.sh' "$tools"
    )
done
