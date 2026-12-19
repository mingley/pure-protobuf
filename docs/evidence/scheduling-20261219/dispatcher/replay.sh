#!/usr/bin/env bash
# Linux. Run from the repository root with four available logical CPUs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
echo "Results in $out"
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
export CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
unset PBRS_BENCH_DISPATCH_CPU
exec 9>"$PBRS_BENCH_LOCK"
flock 9
git worktree add --detach "$out/src" 6d02173e8429da98837f8d8410b2c161e6b2b9ea
(
    cd "$out/src"
    for label in before trial; do
        if [[ $label == trial ]]; then
            git apply "$here/trial.patch"
            cargo test --locked --release --manifest-path rpc-bench/Cargo.toml \
                --bin rpc-bench -- --test-threads=1 2>&1 | tee "$out/tests.log"
        fi
        touch rpc-bench/src/main.rs
        cargo build --locked --release --manifest-path rpc-bench/Cargo.toml 2>&1 | tee "$out/$label.log"
        grep -F 'Compiling pbrs-rpc-bench ' "$out/$label.log"
        cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$label"
    done
    git apply -R "$here/trial.patch"
)
git worktree remove "$out/src"
rustc --edition=2024 -O "$here/clock.rs" -o "$out/clock"
flock -u 9
python3 -B "$here/run.py" "$out/before" "$out/trial" "$out/blocks" \
    --cpus "${SERVER_CPUS:-0,1}" "${CLIENT_CPUS:-2,3}"
client=${CLIENT_CPUS:-2,3}
server=${SERVER_CPUS:-0,1}
python3 -B "$here/clock.py" "$out/clock" "${client#*,}" "${server#*,}" > "$out/clock.csv"
python3 -B "$here/report.py" "$out/blocks" "$out" | tee "$out/cases.md"
