#!/usr/bin/env bash
# Linux x86-64. Run from the repo root with protoc 35.1 and dependencies cached.
set -euo pipefail
d="$PWD/docs/evidence/rx-10l"
out=$(mktemp -d)
echo "Results in $out"
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_NET_OFFLINE=true
cpus=${CPUS:-0-3}
mkdir "$out/stock-src"
git archive 0196d06463d1758445f9183fd6505edc5edfe708 Cargo.toml Cargo.lock README.md \
    build.rs src vendor pbrs-grpc proto rpc-bench protobuf-tonic \
    examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/stock-src"
python3 -B "$d/prepare.py" "$out/obs-src"
for arm in stock obs; do
    cargo build --locked --offline --release --no-default-features \
        --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
taskset -c "$cpus" python3 -B "$d/capture.py" "$out/wakes.json.xz" "$out/stock" "$out/obs"
taskset -c "$cpus" python3 -B "$d/../rx-10k/control.py" "$out/aa.json.gz" "$out/stock"
TOKIO_WORKER_THREADS=2 taskset -c "$cpus" "$out/stock" fairness \
    --scenario rpc-bench/scenarios/fairness.json --smoke --output "$out/fair.json"
python3 -B "$d/report.py" "$out"
