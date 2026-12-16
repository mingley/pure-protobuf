#!/usr/bin/env bash
# From the repository root on Linux, with protoc 35.1 and cached dependencies.
set -euo pipefail
d="$PWD/docs/evidence/rx-10n"
pin=2f75b7a57c42e80085072546963e6cc5d0798a47
out=$(mktemp -d)
echo "Results in $out"
cpus=${CPUS:-0-3}
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="$out/target"
for arm in base trial; do
    mkdir "$out/$arm-src"
    git archive "$pin" Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc \
        proto rpc-bench protobuf-tonic examples/greeter examples/axum-cohost \
        examples/tonic-ports | tar -x -C "$out/$arm-src"
done
git -C "$out/trial-src" apply "$d/late.patch" "$d/controls.patch"
python3 -B "$d/observer.py" "$out/obs-src" "$out/trial-src"
for arm in base trial obs; do
    cargo build --release --locked --offline --manifest-path "$out/$arm-src/rpc-bench/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
done
for n in 1 2 3; do
    taskset -c "$cpus" python3 -B "$d/../rx-10j/compare.py" "$out/pairs-$n.json.gz" \
        --capture "$out/base" "$out/trial"
done
for arm in base trial; do
    TOKIO_WORKER_THREADS=2 taskset -c "$cpus" "$out/$arm" fairness --smoke \
        --scenario rpc-bench/scenarios/fairness.json --output "$out/$arm-fair.json"
done
taskset -c "$cpus" python3 -B "$d/check.py" "$out/events.json.xz" --capture "$out/base" "$out/obs"
taskset -c "$cpus" python3 -B "$d/check.py" "$out/reverse.json.xz" --capture "$out/base" "$out/obs" --reverse
python3 -B "$d/../rx-10m/pairs.py" "$out"
(
    cd "$out/trial-src"
    cargo test --offline --locked -p pbrs-grpc --lib
    cargo test --offline --locked -p pbrs-grpc --test deadline_admission --test pre_shape_reset \
        --test server_deadline_extended --test sv09_streaming
    cargo test --offline --locked -p pbrs-grpc --test resource_bounds -- \
        test_competing_small_rpcs_progress_under_bulk_stream_load \
        test_mixed_bulk_slow_idle_reset_fairness \
        test_overload_explicit_status_rejection_no_silent_buffering \
        test_cancellation_cleanup_drops_call_futures_and_quiesces
)
