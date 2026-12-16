#!/usr/bin/env bash
# Run from the repository root. All generated files live under a fresh directory.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
cd "$root"
base=8f86430a5cf58a25b4b008b655ee3b75e8a60ff2
trial=5e618c567049d4181fb09a43b06d6dd286302bf3
dir="$root/docs/evidence/grpc-empty-metadata"
out=$(mktemp -d)
echo "Results in $out"
mkdir "$out/src"
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src vendor \
    pbrs-grpc proto rpc-bench protobuf-tonic examples/{greeter,axum-cohost,tonic-ports} |
    tar -x -C "$out/src"
git show "$trial:pbrs-grpc/src/metadata.rs" > "$out/candidate.rs"
git show "$base:tests/proof/codec_benchmark/src/main.rs" > "$out/clock.rs"
cd "$out"
export CARGO_TARGET_DIR="$out/target"
bench=src/rpc-bench
mkdir -p "$bench/src/bin"
{
    cat "$dir/probe.rs"
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/!p; }' clock.rs |
        sed 's/"allocations"/"allocation-counts"/g'
} > "$bench/src/bin/metadata_probe.rs"
# Expose libc, already locked, to the private CPU clock.
sed -i '/^\[dependencies\]$/a libc = "=0.2.189"' "$bench/Cargo.toml"
cargo metadata --format-version 1 --manifest-path "$bench/Cargo.toml" >/dev/null
for arm in base trial; do
    if [[ $arm == trial ]]; then
        cp candidate.rs src/pbrs-grpc/src/metadata.rs
    fi
    for mode in time alloc; do
        extra=()
        if [[ $mode == alloc ]]; then
            extra=(--features allocation-counts)
        fi
        cargo build --release --locked --offline --manifest-path "$bench/Cargo.toml" \
            --bin metadata_probe --jobs 1 "${extra[@]}"
        cp "$CARGO_TARGET_DIR/release/metadata_probe" "$arm.$mode"
        "./$arm.$mode" clone 2000
    done
    python3 -B "$dir/counts.py" "$arm"
    python3 -B "$dir/frames.py" "$arm.cg"
done
taskset -c "${CPU:-2}" python3 -B "$dir/timing.py" --capture cpu.json
if [[ -n "${CHECK_CPU:-}" ]]; then
    taskset -c "$CHECK_CPU" python3 -B "$dir/timing.py" --capture placement.json
fi
