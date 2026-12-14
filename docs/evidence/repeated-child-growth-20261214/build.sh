#!/usr/bin/env bash
# Use a new directory outside the repository for the baseline and the updated build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=c77fbe0fa8a16105f9a42baed7711fd31db05e22
consumer=src/tests/proof/codec_benchmark
label=$1
if [[ "$label" == base ]]; then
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
        cat "$here/fixture.rs.inc"
        sed -n '/^fn exercise/,$p' "$here/../repeated-child-runs-20261214/batch.rs.inc" |
            sed 's/let mut edited = sample.clone();/let mut edited = parse();/'
    } > "$consumer/src/bin/field.rs"
    cp "$consumer/src/bin/field.rs" "$consumer/src/bin/mirror.rs"
fi
cmp "$consumer/src/bin/field.rs" "$consumer/src/bin/mirror.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
mkdir "$label"
mkdir "$label"/{field,mirror}
args=(--release --locked --manifest-path "$consumer/Cargo.toml" --bin field --bin mirror)
for extension in time alloc; do
    if [[ $extension == alloc ]]; then args+=(--features allocations); fi
    cargo build "${args[@]}"
    for link in field mirror; do
        cp "target/release/$link" "$label/$link/field.$extension"
        for peer in prost pbrs; do
            "$label/$link/field.$extension" "$peer" read sharelowafter 4 500
            "$label/$link/field.$extension" "$peer" write slicehighbefore 32 500
        done
    done
done
