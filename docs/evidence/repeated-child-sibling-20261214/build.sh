#!/usr/bin/env bash
# Start in an empty scratch directory. Reuse PK-04bl's fixture and PK-04bk's oracle.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=8a7e12c59a6ec8227a3cf340649517a4ec306bc5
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
python3 -B "$here/../repeated-child-limit-20261214/edits.py"
sed -i '
    /let number = if mode.contains("high")/i\    let payload = vec![9; if mode.contains("large") {65536} else {4096}];
    s/\&\[9; 4096\]/\&payload/g
    s/if mode.ends_with("split") {/if mode.ends_with("sixteen") {\n        16\n    } else if mode.ends_with("split") {/
    s/let width = if mode.contains("vary") {/let width = if mode.contains("wide") \&\& i == 4 {\n            124\n        } else if mode.contains("vary") {/
' "$consumer/src/bin/field.rs"
cp "$consumer/build.rs" original.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
args=(--locked --release --manifest-path "$consumer/Cargo.toml" --bin field)
for label in current sibling borrow combined inline; do
    mkdir "$label"
    cp original.rs "$consumer/build.rs"
    case "$label" in
        current) ;;
        inline)
            sed -i '/^    pub fn push(&mut self, value: T) {/i\    #[inline(always)]' src/src/repeated.rs
            ;;
        *)
            {
                sed '$d' original.rs
                if [[ $label != borrow ]]; then cat "$here/sibling.rs.inc"; fi
                if [[ $label != sibling ]]; then cat "$here/borrow.rs.inc"; fi
                echo '}'
            } > "$consumer/build.rs"
            ;;
    esac
    cargo build "${args[@]}"
    cp target/release/field "$label/field.time"
    cargo build "${args[@]}" --features allocations
    cp target/release/field "$label/field.alloc"
    (
        cd "$label"
        tools="$here/../string-map-output-20261214/stacks.sh"
        sed -e 's/^for case in .*/for case in sharehighafter5 sharehighsixteen5; do/' \
            -e 's/pbrs rpc/pbrs parse/' -e 's/warm map output/parse and drop generated batch/' \
            "$tools" > stacks.sh
        bash -c 'source stacks.sh' "$tools"
    )
done
