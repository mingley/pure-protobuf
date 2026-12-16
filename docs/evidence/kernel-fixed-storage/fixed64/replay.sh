#!/usr/bin/env bash
# Run from the repo root. Only --measure and --controls collect timings.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mode=${1:---verify}
case "$mode" in
    --verify) ;;
    --measure|--controls) : "${CPU:?set a quiet logical CPU}" ;;
    *) echo "usage: $0 [--verify|--measure|--controls]" >&2; exit 2 ;;
esac
[[ $(protoc --version) == "libprotoc 35.1" ]]
out=$(mktemp -d)
echo "Scratch results in $out"
# Reuse only the schema, pinned dependency lock and local harness setup.
cp "$here/probe.rs" "$out/read.rs"
sed -n '1,/^fi$/p' docs/evidence/kernel-packed-decode/build.sh |
    sed -E 's/git archive [a-f0-9]{40} /git archive ee944ee9643b57af38020c7d9d5afebb8cc7d3cf /' > "$out/setup.sh"
bash "$out/setup.sh" "$out" base
PYTHONPATH="$PWD/docs/evidence/kernel-packed" python3 -B "$here/variants.py" "$out"
cd "$out"
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1
build() {
    cargo build --locked --release --offline --manifest-path probe/Cargo.toml "$@"
}
for name in chain tail index array chunks single; do
    cp "$name.rs" probe/src/kernel_methods.rs
    build
    cp target/release/kernel-packed "clock-$name"
    for f in data/f3-*; do "./clock-$name" "$f" check; done
    if [[ $name == chain || $name == tail ]]; then
        build --features meter
        for variant in Generated Slots Pairs Padded Dense Contiguous Whole; do
            result=$(target/release/kernel-packed data/f3-256 "$variant" fresh 5000)
            echo "$name $variant $result"
            [[ $result == "5000 10255000 5000" ]]
        done
    fi
    if [[ $mode == --controls ]]; then break; fi
done
if [[ $mode != --verify ]]; then
    taskset -c "$CPU" python3 -B "$here/report.py" "$out/results.json" "$mode"
fi
