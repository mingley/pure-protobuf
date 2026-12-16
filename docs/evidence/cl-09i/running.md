# Reproduce the unary storage comparison

Run from the project root. Python 3.11 or newer can read the samples
offline. [Results](README.md) · [Published client tables](../../benchmarks/README.md#unary-client-update)

```bash
python3 -B docs/evidence/cl-09i/replay.py
python3 -B docs/evidence/cl-09i/control.py docs/evidence/cl-09i/tls-control
for arm in both tonic repeat current; do
    python3 -B docs/evidence/cl-09h/paired.py "docs/evidence/cl-09i/$arm"
done
python3 -B docs/benchmarks/targets.py --sx-clients
```

## Build and inspect the two clients

Use Linux x86-64, GNU binutils, Rust 1.100.0 and protoc 35.1. Prepare
[the SX fixture, grpc-go peer and allocation counter](../sx-client-go/reproduce.md).
Keep `SX_GRPC_DIR` and `GRPC_BENCH_ROOT` set to absolute paths. Use a
checkout containing both revisions and cached locked dependencies.

```bash
set -euo pipefail
d=$PWD/docs/evidence/cl-09i
out=$(mktemp -d)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
for arm in base both; do
    rev=af77c385afec565844bfd7928086c1437d9dbf10
    src="$out/$arm"
    mkdir "$src"
    git archive "$rev" Cargo.toml Cargo.lock README.md bench/sx/client build.rs \
        examples pbrs-grpc proto protobuf-tonic rpc-bench src vendor \
        tests/proof/codec_benchmark/src/main.rs | tar -xf - -C "$src"
    if [[ "$arm" = both ]]; then
        (cd "$src" && git apply "$d/smaller.patch")
    fi
    bash "$d/add-probe.sh" "$src"
    CARGO_TARGET_DIR="$out/build-$arm" cargo build --release --locked --offline \
        --manifest-path "$src/bench/sx/client/Cargo.toml"
    cp "$out/build-$arm/release/client-pbrs" "$out/$arm.client"
    "$out/build-$arm/release/unpolled" "$SX_GRPC_DIR/codec/data/small.pb"
done
python3 -B "$d/layout.py" "$out/base.client" "$out/both.client"
```

The two source snapshots differ only in `pbrs-grpc/src/client/unary.rs`.
The original capture reused one target directory, changing that file
and checking it against the held patch. The instructions
above use two fresh directories. Executable hashes depend on build paths.
Keep unstripped binaries for [layout.py](layout.py). It reads the Rust
trait object method relocations and x86-64 function entries in these
specific release builds. Compiler layout and assembly can change.

[The standalone probe](unpolled.rs) has one lazy channel. It checks the
54-byte wire and uses both `BenchClient::unary` and `Channel::unary`,
each with the same owned generated request. It uses a lazy channel and
never polls the call or opens a socket.
After warmup it counts only call construction, verifying identical sizes
and counts for 64 repeats per API and input. It checks a zero-byte message
as a control and repeats with a configured timeout. The timer can run
only after the first poll. The same [allocation counter](../../../tests/proof/codec_benchmark/src/main.rs)
measures both versions.

## Check a small worker stack

The single-thread Rust driver runs on its main thread. On a quiet Linux
host, check each release client with a 256 KiB main-thread stack limit.
This uses the same four workloads. Exclude these runs from timing.

```bash
unset GOMAXPROCS LD_PRELOAD BENCH_ALLOC_FILE
export SCPU=0,1,2 CCPU=3
python3 -B "$d/stack.py" "$out/base.client" "$out/both.client"
```

## Exercise the clients on the wire

Use four separate available cores on a quiet host. Keep one client CPU
and give three to grpc-go. Use the pinned Go binary for every leg. The
[driver](../cl-09h/paired.py) alternates run order. It restarts the peer
for every run, checks reply bytes and status, and separates timing from
allocation counting. Each client uses one thread. One in flight uses
one connection. The 128-call case uses 16 connections with eight calls
each. Every timed run measures two seconds after a half-second warmup.
Allocation runs use a one-second window.

```bash
unset GOMAXPROCS LD_PRELOAD BENCH_ALLOC_FILE
export SCPU=0,1,2 CCPU=3
python3 -B "$d/../cl-09h/paired.py" "$out/changes" \
    --capture "$out/base.client" "$out/both.client"
python3 -B "$d/../cl-09h/paired.py" "$out/peers" --tonic "$out/both.client"
python3 -B "$d/../cl-09h/paired.py" "$out/repeat" --capture "$out/base.client" "$out/both.client"
python3 -B "$d/../cl-09h/paired.py" "$out/current" --tonic "$out/base.client"
```

The second and fourth commands run Tonic 0.14.9 with Prost 0.14.6 and the generated
pbrs client from one binary per comparison. The second uses the held candidate
and the fourth uses the original. The third command repeats the
complete first comparison. We added the repeat after seeing lower TLS
throughput at one in flight. We then measured the original against
Tonic because the candidate remained slower in that case.
The [same-codec comparison](../../benchmarks/README.md#grpc-with-the-same-codec)
measures transport on its own recorded revision.

## Repeat the TLS control

The [control](control.py) starts one grpc-go process on three cores and
runs 16 clients in sequence on the fourth. Each uses one connection, one
outstanding unary request, 0.5 seconds of warmup and two seconds of timing.
Each of the four driver/build combinations occupies each position once and
follows each of the other three once within blocks. Reuse the binaries
from the build section. `--rebuilt` permits different binary hashes for a
new run. Omit it to verify the exact recorded builds. Both modes check
the SX payload, TLS files, method and placement.

```bash
SCPU=0,1,2 CCPU=3 python3 -B "$d/control.py" "$out/tls-control" \
    --capture "$out/base.client" "$out/both.client" --rebuilt
python3 -B "$d/control.py" "$out/tls-control" --rebuilt
```

## Verify behavior

Apply `smaller.patch` to a separate checkout at `af77c38` to test the
held change. Use the same commands without the patch for the baseline.

```bash
cargo test --locked -p pbrs-grpc --lib --test endpoint_origin --test binlog \
    --test hedge_commit --test hedge_supervision --test call_unpolled_drop \
    --test retry_deadline_boundary --test early_upload_response --test retry_safety \
    --test streaming_final_status --test policy_retry --test telemetry --test tls \
    --test hostile --test regress_metadata --test interop_assertions --test rpc --test gaps
cargo test --locked -p pbrs-grpc --test serving a_dead_channel_redials_the_same_address
cargo test --locked -p pbrs-grpc --test serving -- unary response_interceptor_stamps service_ext_on_response_stamps
cargo clippy --locked -p pbrs-grpc --lib -- -D warnings
cargo +1.85.0 check --locked -p pbrs-grpc --lib
```

Repeat the [mixed-peer commands](../cl-09h/running.md#check-the-public-client)
on the candidate source. See [individual interop cases](interop.json).
