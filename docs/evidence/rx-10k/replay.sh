#!/usr/bin/env bash
# Linux x86-64. Run from the repo root with protoc 35.1 and dependencies cached.
set -euo pipefail
d="$PWD/docs/evidence/rx-10k"
out=$(mktemp -d)
echo "Results in $out"
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_NET_OFFLINE=true
cpus=${CPUS:-0-3}
mkdir "$out/stock-src"
git archive 83af17c6c29a5597b75e1623f5946dbc2ed82c1d Cargo.toml Cargo.lock README.md \
    build.rs src vendor pbrs-grpc proto rpc-bench protobuf-tonic \
    examples/greeter examples/axum-cohost examples/tonic-ports | tar -x -C "$out/stock-src"
python3 -B "$d/prepare.py" "$out/obs-src"
cc -O2 -Wall -Wextra -Werror -fPIC -shared -pthread "$d/socket.c" -o "$out/observer.so"
for arm in stock obs large large-obs; do
    case "$arm" in
        stock|large) tree="$out/stock-src" ;;
        *) tree="$out/obs-src" ;;
    esac
    if [[ $arm == large* ]]; then
        file="$tree/pbrs-grpc/src/h2_backend/codec/framed_write.rs"
        grep -qx 'const CHAIN_THRESHOLD: usize = 4096;' "$file"
        sed -i 's/^const CHAIN_THRESHOLD: usize = 4096;/const CHAIN_THRESHOLD: usize = 8192;/' "$file"
    fi
    cargo build --locked --offline --release --no-default-features \
        --manifest-path "$tree/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
taskset -c "$cpus" python3 -B "$d/capture.py" "$out/writes.json.xz" \
    "$out/stock" "$out/obs" "$out/observer.so"
taskset -c "$cpus" python3 -B "$d/control.py" "$out/aa.json.gz" "$out/stock"
taskset -c "$cpus" python3 -B "$d/../rx-10j/compare.py" "$out/paired.json.gz" \
    --capture "$out/stock" "$out/large"
taskset -c "$cpus" python3 -B "$d/capture.py" "$out/large.json.xz" \
    "$out/stock" "$out/large-obs" "$out/observer.so"
for archive in writes large; do
    python3 -B "$d/report.py" "$out/$archive.json.xz"
done
for arm in stock large; do
    TOKIO_WORKER_THREADS=2 taskset -c "$cpus" "$out/$arm" fairness \
        --scenario rpc-bench/scenarios/fairness.json --smoke --output "$out/$arm-fair.json"
done
