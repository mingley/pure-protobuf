#!/usr/bin/env bash
# In one fresh directory run base, record its costs, then run trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
pin=d22c80ed41d3afa06b07144b5b35465398d30c81
rev=${1:-}
crate=src/tests/proof/codec_benchmark
case "$rev" in
    base)
        mkdir src normal shuffled
        git -C "$repo" archive "$pin" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark rpc-bench/proto | tar -xf - -C src
        mkdir -p "$crate/src/bin"
        {
            cat "$here/../fields.proto"
            sed -n '/^message Nested/,$p' "$here/../fields.proto" | \
                sed -e 's/message Nested/message Readings/' \
                    -e 's/repeated_nested_message/readings_nested_message/'
        } > src/proto/codec_cases.proto
        sed -i '$d' "$crate/build.rs"
        cat >> "$crate/build.rs" <<'RS'
    let bench = root.join("rpc-bench/proto");
    let control = bench.join("grpc/testing/control.proto");
    pbrs::codegen::Config::new()
        .emit_deps(true)
        .extern_path(".google.protobuf", "::pbrs::wkt")
        .out_dir(out.join("pbrs"))
        .compile_protos(&[&control], &[&bench, &include])
        .unwrap();
    prost_build::Config::new()
        .compile_well_known_types()
        .out_dir(out.join("prost"))
        .compile_protos(&[&control], &[&bench, &include])
        .unwrap();
}
RS
        {
            sed '/^fn sum(/,$d' "$crate/src/main.rs"
            sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
                "$here/../../packed-construction-20261211/packed.rs"
            sed -n '/^fn sample(/,/^}/p' "$here/../../scalar-merge-20261213/merge.rs"
            cat "$here/probe.rs"
        } > "$crate/src/bin/probe.rs"
        ;;
    trial)
        test -s normal/base.json
        test -s normal/base.svg
        patch --batch --fuzz=0 -p1 -d src < "$here/first.patch"
        test "$(git hash-object src/src/codegen/naming.rs)" = 678ff3247dbeebea61b60e8291e77dfd2542aa4a
        touch "$crate/build.rs"
        ;;
    *) exit 2 ;;
esac
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin probe)
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    for link in normal shuffled; do
        if [[ $link == shuffled ]]; then
            flags+=(-- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73')
        fi
        "${build[@]}" --message-format=json-render-diagnostics "${flags[@]}" > cargo.jsonl
        cp "$CARGO_TARGET_DIR/release/probe" "$link/$rev.$mode"
        "$link/$rev.$mode" verify client 1 1
    done
done
cp src/proto/codec_cases.proto "$rev.proto"
python3 -B - "$rev" <<'PY'
import json
import sys
from pathlib import Path
out, = {Path(folder) for line in Path("cargo.jsonl").read_text().splitlines()
        if (folder := json.loads(line).get("out_dir")) and (Path(folder) / "pbrs/control.rs").is_file()}
for peer, files in (("pbrs", ("codec_cases.rs", "control.rs")),
                    ("prost", ("cases.rs", "grpc.testing.rs", "google.protobuf.rs"))):
    with open(sys.argv[1] + "." + peer + ".rs", "xb") as dest:
        for file in files:
            text = (out / peer / file).read_bytes()
            print(file, len(text))
            dest.write(text)
PY
