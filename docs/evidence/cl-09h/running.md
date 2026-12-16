# Replay the unary comparison

[Results](README.md) · [Capture and paired report](paired.py) ·
[Allocation checks](replay.py)

Run from the repository root with Python 3.11 or newer. The replay reads
three [plaintext and TLS profiles](../cl-09g/README.md), checks the
original peer and payload hashes, then validates every row of the three
48-run comparisons. It requires no network access.

```sh
python3 -B docs/evidence/cl-09h/replay.py
python3 -B docs/benchmarks/targets.py --sx-clients
python3 -B docs/benchmarks/test_targets.py
```

## Rebuild the clients

Use Linux x86-64, Rust 1.100.0 and protoc 35.1. Follow the
[grpc-go setup](../sx-client-go/reproduce.md) to prepare the reconstructed
SX fixture, server and allocation counter. That page records the limits of
the upstream source check. Keep `SX_GRPC_DIR` and `GRPC_BENCH_ROOT` set
to absolute paths. The original run used an AMD EPYC 9V74 and a four-CPU
cgroup. No additional CPU throttling was recorded in any pair set.

This uses separate source and output directories. The middle build
isolates the response change on the corrected decoder. The measurements
used the same production sources, with additional tests kept in the
verification checkout.

```bash
set -euo pipefail
d=$PWD/docs/evidence/cl-09h
out=$(mktemp -d)
for arm in base headers both; do
    case "$arm" in
        base) rev=10185649e497f2b109dba410a88e9f3a23125645 ;;
        headers) rev=7b695d4cd6c7814a0bf10d6a39a5444c9f3a79f9 ;;
        both) rev=071d5711a53907ce30d7cb137102dfb095ff62d8 ;;
    esac
    src="$out/$arm"
    mkdir "$src"
    git archive "$rev" Cargo.toml Cargo.lock README.md bench/sx/client build.rs examples \
        pbrs-grpc proto protobuf-tonic rpc-bench src vendor | tar -xf - -C "$src"
    if [[ $arm == headers ]]; then
        (cd "$src" && git apply "$d/headers.patch")
    fi
    CARGO_TARGET_DIR="$out/build-$arm" cargo build --release --locked \
        --manifest-path "$src/bench/sx/client/Cargo.toml"
    cp "$out/build-$arm/release/client-pbrs" "$out/client-$arm"
done
```

## Capture the comparisons

The two generated drivers share one binary for the Tonic comparison.
Each leg starts a fresh grpc-go server on CPU 1 and runs the client on
CPU 3. Replace the IDs with two separate available cores if necessary.
Use a quiet host. The allocation pass loads a counter only into the Rust
process. The Go server samples its own heap counters.

```bash
unset LD_PRELOAD BENCH_ALLOC_FILE GOMAXPROCS
export SCPU=1 CCPU=3
for arm in headers both; do
    python3 -B "$d/paired.py" "$out/run-$arm" \
        --capture "$out/client-base" "$out/client-$arm"
done
python3 -B "$d/paired.py" "$out/run-tonic" --tonic "$out/client-both"
python3 -B "$d/paired.py" "$out/run-tonic"
```

Each driver sends a 54-byte protobuf on one connection with one active
RPC or on 16 connections with eight active calls each. After 0.5 s of
warmup, four time pairs per workload measure two seconds per leg, alternating
the first driver. Two separate allocation pairs measure one second per
leg. Each leg drains outstanding work. The reader checks the schedule,
payload and frame lengths, CPU and rate arithmetic, latency order, zero
errors, allocation instrumentation and at least 10,000 timed completions.

Across the three sets the 96 uninstrumented legs measured 7,388,381
successful calls. The 48 allocation legs added 1,849,626. See the
[headers-only](headers/rows.jsonl), [combined](both/rows.jsonl) and
[Tonic](tonic/rows.jsonl) rows. Each report prints medians, paired
ratios and every repeat. Lower CPU and latency are better. These runs
hold concurrency fixed. Check p99 at equal offered load separately.

For the independent response probe and whole-process profiles, install
Node.js, iproute2 and Valgrind 3.24.0. These captures use a fresh process
for each arm and transport. The saved profiles omit no allocation sites.

```bash
for arm in base headers both; do
    CLIENT_BIN="$out/client-$arm" bash docs/evidence/cl-09g/capture.sh "$out/heap-$arm"
    python3 -B docs/evidence/cl-09g/replay.py "$out/heap-$arm"
done
```

## Check the public client

```sh
cargo test --locked -p pbrs-grpc --lib --test endpoint_origin --test rpc --test gaps \
  --test regress_metadata --test hostile --test interop_assertions
cargo test --locked -p pbrs-grpc --test serving a_dead_channel_redials_the_same_address
cargo test --locked -p pbrs-grpc --features zstd --test endpoint_origin warm_bare_replies
bash scripts/grpc-interop.sh
bash scripts/grpc-interop.sh --use-tls
bash scripts/grpc-interop.sh --self-only --use-mtls
bash scripts/grpc-interop-tonic.sh
```
