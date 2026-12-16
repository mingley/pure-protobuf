#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# -eq 0 ]]; then
    python3 -B "$study/check.py"
    python3 -B "$study/repeat.py"
    python3 -B "$study/controls.py"
    exit 0
fi
repo=$(git -C "$study" rev-parse --show-toplevel)
mkdir "$1"
cd "$1"
cp "$study"/{capture.py,repeat.py,witness.rs,check.py,controls.py} .
repository=$repo
original=c1637bccf34338f8907bb07937c2f8c1c10655c4
mkdir src
git -C "$repository" archive "$original" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark tests/repeated_storage.rs |tar -x -C src
evidence="$repository/docs/evidence/codec-nested-20261211"
cp "$evidence"/{nested.rs,probe.py} .
entry=src/tests/proof/codec_benchmark/src/main.rs
cp "$entry" main.rs.orig
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed -n '/^fn touch_p_node(/,/^fn touch_p_rpc(/{ /^fn touch_p_rpc(/!p; }' main.rs.orig
    sed '/^fn measure/i#[inline(never)]' nested.rs
} > "$entry"
sed 's/pbrs_codec_proof::main/pbrs_codec_proof::measure/g;s/fresh packed setter and first write, 16 words/fresh nested builder, depth four/;s/reused output, 4096 iterations and warm-up/1,000 iterations and 100 warm-ups/; /labels = line\[3:\].split/a\            labels = [main if label.startswith(main + "::<") else label for label in labels]' "$repository/docs/evidence/packed-conversion-20261212/flame.py" > flame.py
sed -n '/^use pbrs::Repeated;/,/^#\[cfg(feature = "conformance")\]/{ /^#\[cfg(feature = "conformance")\]/!p; }' src/tests/repeated_storage.rs >counter.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
manifest=src/tests/proof/codec_benchmark/Cargo.toml
entry=src/tests/proof/codec_benchmark/src/main.rs
build() {
    feature=()
    if [[ "$1" == *.alloc ]]; then feature+=(--features allocations);fi
    cargo build --release --locked --manifest-path "$manifest" "${feature[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$1"
    ./"$1" node4 pbrs 1000
    sha256sum "$1" "$entry" src/src/lazy.rs "$manifest" src/tests/proof/codec_benchmark/Cargo.lock
    find target/release/build -path "*/out/pbrs/codec_cases.rs" -o -path "*/out/prost/cases.rs" | sort | xargs sha256sum
}
for arm in base new; do
    if [[ "$arm" == new ]]; then
        (cd src && git apply "$study/owned.patch")
    fi
    build "$arm"
    python3 -B capture.py "$arm"
    build "$arm.alloc"
    if [[ "$arm" == base ]]; then name=legacy; else name=current; fi
    generated=$(find target/release/build -path '*/out/pbrs/codec_cases.rs' -print -quit)
    cp "$generated" "$name.rs"
done
python3 -B probe.py --run
python3 -B check.py
python3 -B repeat.py --run
python3 -B controls.py --run
package=src/tests/proof/codec_benchmark
mkdir -p "$package/tests/compat"
cp witness.rs "$package/tests/compat/main.rs"
cp counter.rs legacy.rs current.rs "$package/tests/compat"
cargo test --offline --locked --release --manifest-path "$package/Cargo.toml" --test compat
