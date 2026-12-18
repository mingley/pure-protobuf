# Run pbrs in the SX benchmark

[Benchmark tables](../../docs/benchmarks/README.md#sx-workloads) · [Codec results and gaps](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-codec/README.md) · [SX's 50 comparisons](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md) · [Generated bindings](build.rs)

Use Linux with `protoc`, Cargo, Python 3.10+, `taskset` and two source
trees. The adapter consumes the original schema and binary inputs. It does
not vendor SX or require its compiler to compare Rust implementations.
Build tools and the benchmarks run locally.

## Compare the Rust codecs

Start at the pure-protobuf root. Use a fresh output directory for each run.
The SX driver appends to its result file.

```sh
set -euo pipefail
work=$(mktemp -d)
git clone --no-checkout https://git.swipelab.com/sx/sx.git "$work/sx"
git -C "$work/sx" checkout --detach a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e
export SX_GRPC_DIR="$work/sx/bench/grpc"
export GRPC_BENCH_ROOT="$work/bench"
export CARGO_TARGET_DIR="$work/target"
mkdir -p "$GRPC_BENCH_ROOT/bin"
s="$PWD/bench/sx"
(cd "$SX_GRPC_DIR" && sha256sum -c "$s/fixtures.sha256")
cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p codec-prost
cargo build --locked --release --manifest-path "$s/Cargo.toml"
cargo test --locked --release --manifest-path "$s/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/codec-prost" "$CARGO_TARGET_DIR/release/codec-pbrs" "$GRPC_BENCH_ROOT/bin/"
driver="$GRPC_BENCH_ROOT/bin/codec-pbrs"
"$driver" "$SX_GRPC_DIR/codec/data" --check
DRIVERS="codec-pbrs codec-prost" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/codec.jsonl"
python3 -B "$s/report.py" "$work/codec.jsonl"
```

The report requires 60 observations. A ratio above one favors pbrs. A
win counts only when pbrs takes less time than every included peer that
repeat. The best peer column uses the lowest median. For the complete
codec comparison, follow [SX's build procedure](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
on one host, install `codec-pbrs` beside the other drivers and run this
in the same shell.

```sh
DRIVERS="codec-upb codec-upb-fasttable codec-protobuf-cpp codec-prost codec-go codec-sx codec-pbrs" \
  REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/full.jsonl"
python3 -B "$s/report.py" --full "$work/full.jsonl"
```

This requires 285 observations including the three decode-only variants.
The reporter checks rows and samples. It cannot establish whether files
came from one machine. Keep the original output, build pins and host record
together. Never combine downloaded results with local numbers.

## Include the cost of reading packed values

Use this control when the application actually reads the arrays.
The Rust driver includes an independent Prost arm for the extra operation.
Keep it separate from the SX driver scores.

```sh
for rep in 1 2 3; do
  for impl in pbrs prost; do
    flags=()
    if [ "$impl" = prost ]; then flags=(--prost); fi
    taskset -c 0 "$driver" "$SX_GRPC_DIR/codec/data" --packed "${flags[@]}" |
      sed "s/^{/{\"rep\":\"$rep\",/"
  done
done > "$work/packed.jsonl"
python3 -B "$s/report.py" "$work/codec.jsonl" --packed "$work/packed.jsonl"
python3 -B "$s/test_report.py"
```

## Compare pbrs-grpc and Tonic servers

[One-core results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-server/README.md) · [Server source](server/src/main.rs) · [Run wrapper](server/run.sh)

Use the exported paths from the [codec setup](#compare-the-rust-codecs).
You can skip the codec builds and timings. Build the original load
generator, server and allocation counter on Linux with glibc. The
counter runs only in the separate allocation pass. `ss`, OpenSSL and
a free loopback port 50051 are required.

```sh
cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p loadgen -p server-tonic
cargo build --locked --release --manifest-path "$s/server/Cargo.toml"
for b in loadgen server-tonic server-pbrs; do
  cp "$CARGO_TARGET_DIR/release/$b" "$GRPC_BENCH_ROOT/bin/$b"
done
cc -O2 -shared -fPIC -o "$GRPC_BENCH_ROOT/bin/alloc-count.so" "$SX_GRPC_DIR/call/alloc/count.c"
CORES=1 LOADGEN_CPUS=1-3 LOADGEN_THREADS=4 bash "$s/server/run.sh" "$work/one-core.jsonl"
python3 -B "$s/server/report.py" "$work/one-core.jsonl" --cores 1
python3 -B "$s/server/test_report.py"
```

The local example uses four load threads on three logical CPUs.
For SX's x86-64 layout use eight distinct physical cores. On a host
where one hardware thread of each performance core has the following
CPU number, run the two server sizes together.

```sh
CORES="1 all" SERVER_CPUS=0,2,4,6 LOADGEN_CPUS=8,10,12,14 \
  bash "$s/server/run.sh" "$work/both-sizes.jsonl"
python3 -B "$s/server/report.py" "$work/both-sizes.jsonl"
```

The wrapper adds `server-pbrs` to a temporary copy of SX's dispatch
table and leaves the checkout untouched. SX generates test certificates
inside `GRPC_BENCH_ROOT`. Use a private, disposable directory. The
one-core run always uses CPU 0. Verify CPU topology, affinity, quota
and load-generator headroom on the actual host before interpreting the
comparison.

For a quick functional check use `CORES=1 PASSES=time REPS=1 LOADS=pingpong
WARMUP=1 MEASURE=1` with the same wrapper and a new output path. The wrapper
rejects samples with errors. The full reporter additionally checks both
servers, transport modes, concurrency levels, measurement windows and
repeat counts. A smoke test cannot fill the performance table.

### Score all six servers

Build the pinned SX, Go and both C++ servers into the same isolated
`GRPC_BENCH_ROOT` as the Rust servers. Use the [upstream build and
measurement procedure](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md).
Capture a fresh file on one host. Keep older reports separate.

```sh
IMPLS="cpp-cq cpp-callback go tonic sx pbrs" CORES="1 all" \
  SERVER_CPUS=0,2,4,6 LOADGEN_CPUS=8,10,12,14 \
  bash "$s/server/run.sh" "$work/all-servers.jsonl"
python3 -B "$s/server/report.py" "$work/all-servers.jsonl" --full
```

`--full` requires 384 rows across both core counts, or 192 for
`--full --cores 1`. In each workload the fastest peer by median
throughput supplies the comparison rate, p99, CPU and memory figures.
Each repeat counts as a win only if pbrs beats every peer in that
repeat. Allocation counts come from a separate pass. Go reports
runtime heap allocations while the other servers use malloc hooks.
The reporter can check the records but cannot verify host identity,
affinity or binary provenance. Archive those alongside the raw JSONL.

## Compare pbrs-grpc and Tonic clients

[Tonic server](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client/README.md) · [grpc-go server](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client-go/README.md) · [Go setup](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client-go/reproduce.md) · [Generated calls](client/src/driver.rs) · [Run wrapper](client/run.sh)

Use the path exports and fixture check from the [codec setup](#compare-the-rust-codecs)
and the Linux tools from the [server setup](#compare-pbrs-grpc-and-tonic-servers).
Skip the other measurements. To compare the two generated clients and
the raw h2 generator against the same Tonic server, run the following.

```sh
cargo build --locked --release --manifest-path "$SX_GRPC_DIR/Cargo.toml" -p loadgen -p server-tonic
cargo build --locked --release --manifest-path "$s/client/Cargo.toml"
cargo test --locked --manifest-path "$s/client/Cargo.toml"
for b in loadgen server-tonic client-pbrs; do
  cp "$CARGO_TARGET_DIR/release/$b" "$GRPC_BENCH_ROOT/bin/$b"
done
cc -O2 -shared -fPIC -o "$GRPC_BENCH_ROOT/bin/alloc-count.so" "$SX_GRPC_DIR/call/alloc/count.c"
IMPLS=tonic bash "$s/client/run.sh" "$work/client.jsonl"
python3 -B "$s/client/report.py" "$work/client.jsonl" --server tonic
python3 -B "$s/client/test_report.py"
```

Allow about ten minutes on an idle host. The script uses CPU 0 for the
server, CPU 1 for each single-threaded client in turn, a private TLS
directory and a fresh output file. It rotates client order across three
repeats. Allocation counting runs separately. The raw generator sends a
prebuilt frame. Both generated clients clone, encode, decode and check
every reply, then check the final stream status.

To change the server, install SX's `server-go` or `server-cpp` beside
`server-tonic`, select `IMPLS=go` or `IMPLS=cpp-callback` and use a
new result path. Pass the same name to `--server` when replaying.
Keep these single-thread comparisons separate from SX's multi-thread
load generator and native SX client results.

## Diagnose a single plaintext stream

[Results and raw profiles](../../docs/evidence/sx-client-stream/README.md) · [Runner](client/profile-stream.sh) · [Report](client/stream_profile.py)

Use the [client setup](#compare-pbrs-grpc-and-tonic-clients) through
the binary copies. Skip the allocation counter and full matrix. Install
GNU `nm`, gzip and Valgrind with Callgrind. Keep the unstripped release
binary. The profile reader checks the Rust symbols for the recorded
build and fails if it cannot match the measurement boundaries.

```sh
bash "$s/client/profile-stream.sh" "$work/streams"
python3 -B "$s/client/stream_profile.py" "$work/streams" --without-scheduler
cargo build --locked --release --manifest-path "$s/client/Cargo.toml" --features scheduler-stats
cargo test --locked --manifest-path "$s/client/Cargo.toml" --features scheduler-stats
mkdir -p "$work/scheduler/bin"
cp "$CARGO_TARGET_DIR/release/client-pbrs" "$GRPC_BENCH_ROOT/bin/server-tonic" "$work/scheduler/bin/"
GRPC_BENCH_ROOT="$work/scheduler" bash "$s/client/profile-stream.sh" "$work/streams" --scheduler
python3 -B "$s/client/stream_profile.py" "$work/streams"
python3 -B "$s/client/test_stream_profile.py"
```

The first command records six alternating timing pairs and three
separate Callgrind pairs. The optional `scheduler-stats` build reads
Linux `/proc/thread-self/schedstat` and `status` for six more pairs.
Keep that binary in its own directory. Replay the three passes together.
Only the first pass contributes timing results.
