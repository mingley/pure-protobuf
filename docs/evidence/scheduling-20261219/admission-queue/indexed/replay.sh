#!/usr/bin/env bash
# Replay from the repository root. Use an idle Linux host with four available CPUs.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=$(mktemp -d)
echo "Results in $out"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
profile=${1:-queue}
exec 9>"$PBRS_BENCH_LOCK"
case "$profile" in
  queue|guarded|batch|one|two|three)
    args=()
    if [[ $profile != queue ]]; then args+=("$profile"); fi
    for config in release lto; do
      if [[ $config == lto ]]; then
        export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
      else
        unset CARGO_PROFILE_RELEASE_LTO CARGO_PROFILE_RELEASE_CODEGEN_UNITS
      fi
      run="$out/$config"
      flock -s 9
      python3 -B "$d/run.py" build "$run" "${args[@]}"
      flock -u 9
      flock 9
      taskset -c "${CORE:-3}" python3 -B "$d/run.py" measure "$run"
      python3 -B "$d/run.py" report "$run" | tee "$run/cases.md"
      if [[ $config == release && $profile == queue ]]; then
        python3 -B "$d/memory.py" "$run" > "$run/allocations.csv"
      fi
      flock -u 9
      if [[ $profile == one || $profile == two || $profile == three ]]; then break; fi
    done
    ;;
  load|load-batch|trace)
    before=48abf11b7ea735897aafdcc0e627f1ac67910aba
    indexed=9e188dc06ea1bbdaa3424bae50689e689ef2d550
    if [[ $profile == load-batch ]]; then indexed=54f2b2fa76a80d67f60b08d18d11393de352acf7; fi
    flock -s 9
    for name in before indexed; do
      git worktree add --detach "$out/$name" "${!name}"
      # Recompile both crates when switching equal-version path dependencies.
      touch "$out/$name/pbrs-grpc/src/h2_backend/proto/streams/counts.rs" "$out/$name/rpc-bench/src/main.rs"
      cargo build --locked --release --manifest-path "$out/$name/rpc-bench/Cargo.toml" \
        --target-dir "$out/target" 2>&1 | tee "$out/$name.log"
      grep -F 'Compiling pbrs-grpc ' "$out/$name.log"
      grep -F 'Compiling pbrs-rpc-bench ' "$out/$name.log"
      cp "$out/target/release/rpc-bench" "$out/$name-rpc"
      git worktree remove "$out/$name"
    done
    flock -u 9
    if [[ $profile == trace ]]; then
      python3 -B "$d/saturation.py" "$out/reports.jsonl.gz" --before "$out/before-rpc" \
        --indexed "$out/indexed-rpc" --server-cpus "${SERVER_CPUS:-0,1}" \
        --client-cpus "${CLIENT_CPUS:-2,3}" | tee "$out/cases.md"
      exit 0
    fi
    python3 -B "$d/load.py" "$out/before-rpc" "$out/indexed-rpc" "$out/blocks" \
      --server-cpus "${SERVER_CPUS:-0,1}" --client-cpus "${CLIENT_CPUS:-2,3}"
    python3 -B "$d/compare.py" "$out/blocks" "$out" | tee "$out/cases.md"
    ;;
  *)
    echo "Choose queue, guarded, batch, one, two, three, load, load-batch or trace" >&2
    exit 2
    ;;
esac
