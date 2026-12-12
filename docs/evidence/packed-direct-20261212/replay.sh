#!/usr/bin/env bash
# Compare two builds of the PK-14b consumer. Change only the exported runtime.
set -euo pipefail
trial=$(cd "$(dirname "$0")" && pwd)
here=$(cd "$trial/../packed-fixed-20261212" && pwd)
repo=$(git -C "$trial" rev-parse --show-toplevel)
rev=ccee1f64b65e79520d9638e7992e0480b8a0a5b3
tests=bf2ce149f60fcc9266a364580544131f5ccdccea
variant=${2:-borrow}
case "$variant" in
    borrow|direct) ;;
    *) echo "Usage: $0 NEW_DIRECTORY [borrow|direct]" >&2; exit 2 ;;
esac
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-fixed-20261212/{replay.sh,compare.py,fixed.rs} ||
    { echo "The PK-14b consumer differs from the pin" >&2; exit 1; }
mkdir -- "${1:?pass an unused output directory}"
cd -- "$1"
# Retain the generated peers, schema pin, lockfile guard, flags and counters.
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
for name in base trial; do
    if [[ $name == trial ]]; then
        patch --batch --fuzz=0 -d base -p1 < "$trial/$variant.patch"
    fi
    source <(sed -n '/^for mode in cpu alloc/,/^protoc .*--decode=/p' "$here/replay.sh")
    for mode in cpu alloc; do mv "fixed.$mode" "$name.$mode"; done
done
python3 -B "$trial/measure.py" --run paired.csv.gz > paired.json
python3 -B "$trial/controls.py" --run controls.json
# Exercise the public regression tests against the isolated trial library.
mkdir -p "$crate/tests" "$crate/src/bin"
git -C "$repo" show "$tests:tests/runtime.rs" > "$crate/tests/runtime.rs"
cp base/src/bin/conformance.rs "$crate/src/bin/conformance.rs"
cargo test --release --locked --manifest-path "$crate/Cargo.toml" --test runtime
# Use the locally built upstream runner when its absolute path is supplied.
if [[ -n ${CONFORMANCE_RUNNER:-} ]]; then
    for pass in required_1 required_2 recommended; do
        flags=()
        if [[ $pass == recommended ]]; then flags+=(--enforce_recommended); fi
        mkdir -p "conformance/$pass"
        "$CONFORMANCE_RUNNER" "${flags[@]}" --maximum_edition 2023 \
            --output_dir "$PWD/conformance/$pass" "$CARGO_TARGET_DIR/release/conformance" \
            2>&1 | tee "conformance/$pass/runner.log"
    done
    python3 -B "$repo/scripts/conformance-report.py" conformance \
        "$(cat base/vendor/google/PIN)" "$(cat base/vendor/google/SHA)" \
        "$rev" "$(date -u +%FT%TZ)" 2023 1
fi
