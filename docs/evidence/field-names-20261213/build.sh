#!/usr/bin/env bash
# Run from a new scratch directory. Keep the source path and Rust types fixed.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
pin=bcfe6750d1096a21daa2eb416f54b7c5652cf453
mkdir src normal shuffled
git -C "$repo" archive "$pin" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -xf - -C src
crate=src/tests/proof/codec_benchmark
mkdir -p "$crate/src/bin"
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$here/../packed-construction-20261211/packed.rs"
    sed -n '/^fn sample(/,/^}/p' "$here/../scalar-merge-20261213/merge.rs"
    cat "$here/read.rs"
} > "$crate/src/bin/read.rs"
cp "$here/fields.proto" src/proto/codec_cases.proto
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin read)
for rev in base trial; do
    if [[ $rev == trial ]]; then
        sed -i -e 's/packed_fixed32/series_fixed32/g' \
            -e 's/repeated_nested_message/readings_nested_message/g' \
            src/proto/codec_cases.proto "$crate/src/bin/read.rs"
    fi
    cp src/proto/codec_cases.proto "$rev.proto"
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        for link in normal shuffled; do
            if [[ $link == shuffled ]]; then
                flags+=(-- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73')
            fi
            "${build[@]}" --message-format=json-render-diagnostics "${flags[@]}" > cargo.jsonl
            cp "$CARGO_TARGET_DIR/release/read" "$link/$rev.$mode"
            out=$(python3 -B - <<'PY'
import json
from pathlib import Path
paths = {p for row in map(json.loads, Path("cargo.jsonl").read_text().splitlines())
         if (p := row.get("out_dir")) and (Path(p)/"pbrs/codec_cases.rs").is_file()}
if len(paths) != 1:
    raise ValueError("expected one generated proof consumer")
print(paths.pop())
PY
)
            for file in pbrs/codec_cases.rs prost/cases.rs; do
                saved="$rev.${file%/*}.rs"
                if [[ -e $saved ]]; then
                    cmp "$out/$file" "$saved"
                else
                    cp "$out/$file" "$saved"
                fi
            done
            "$link/$rev.$mode" verify fixed 5 1
        done
    done
done
