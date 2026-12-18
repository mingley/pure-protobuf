# Run the benchmarks

Use Linux, Rust 1.100, Python 3, GCC and `protoc` 35.1. Run from the
repository root on an idle machine. Use the same Bash session throughout.
Use a clean checkout of [`c69e70887`](https://github.com/mingley/pure-protobuf/commit/c69e7088776fea73af1dbc3b97a31aeaf91b31ac) to repeat the published comparisons.
Set `core` to an available CPU. Leave RPCs free to use multiple cores.

```sh
run=$(mktemp -d)
core=3
base=770d5d517f6d66dfc16f949641f1fa327c694e0a
git cat-file -e "$base^{commit}" || git fetch origin "$base"
git rev-parse HEAD
```

## Message codecs

Use the same schema, driver and lockfile with both versions of pbrs. The
[driver](../../tests/proof/codec_benchmark/README.md) checks wire bytes
and decoded values before timing. Allocation counters use separate binaries.

```sh
mkdir "$run/before"
git archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor |
  tar -x -C "$run/before"
git archive HEAD tests/proof/codec_benchmark | tar -x -C "$run/before"

build_codec() {
  manifest="$1/tests/proof/codec_benchmark/Cargo.toml"
  target="$run/codec-$2"
  cargo build --release --locked --manifest-path "$manifest" --target-dir "$target"
  cp "$target/release/pbrs-codec-proof" "$run/$2-cpu"
  cargo build --release --locked --manifest-path "$manifest" --target-dir "$target" --features allocations
  cp "$target/release/pbrs-codec-proof" "$run/$2-counts"
}
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
build_codec "$run/before" before
build_codec "$PWD" current
unset CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL

taskset -c "$core" python3 tests/proof/codec_benchmark/measure.py --packed --pairs 10 \
  --shipping "$run/current-cpu" --allocations "$run/current-counts" \
  --before "$run/before-cpu" "$run/before-counts" --output "$run/packed"
```

For a two-way comparison with Prost, omit the baseline build and `--before`.
See `summary.json` for medians and `samples.csv` for per-process totals.

## Google wire kernel

Use the C upb sources from the locked Google Rust crate. The [comparison](../../bench/kernel.sh)
extracts the original drivers and schema from `$base`, generates the bindings once
and builds both revisions. It compiles C upb with `-O3 -DNDEBUG`. Every timed
executable first checks serialization.

```sh
cargo fetch --locked --manifest-path tonic-bench/Cargo.toml
export UPB_INCLUDE=$(find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -type d \
  -path '*/protobuf-4.35.1-release/libupb' -print -quit)
taskset -c "$core" bash bench/kernel.sh "$run/kernel"
```

`raw.csv` records process CPU for 256 batches after 16 warmup batches. Divide
by `256 × n` for CPU per operation. Batch wall percentiles cover all `n`
operations. Each `heap.txt` line gives the case, build, then seven values
each for parse and clone. They are allocation requests, total requested
bytes, live requested and usable bytes, both live sizes after clear, and
peak requested bytes. The clone meter excludes the live source.

## gRPC

The [loopback driver](../../bench/rpc.py) runs a separate server and client.
It stops on an error or an incomplete run. Each run saves endpoint logs
beside `samples.csv`. For throughput, use release builds with counters off.

```sh
mkdir "$run/rpc-base"
git archive "$base" Cargo.toml Cargo.lock README.md build.rs rustfmt.toml src proto vendor \
  pbrs-grpc protobuf-tonic examples rpc-bench bench/devloop/compression/src/allocator.rs |
  tar -x -C "$run/rpc-base"

build_rpc() {
  cargo build --release --locked --manifest-path "$1/rpc-bench/Cargo.toml" \
    --target-dir "$run/rpc" "${@:3}" &&
    cp "$run/rpc/release/rpc-bench" "$run/$2"
}
build_rpc "$run/rpc-base" before-rpc
build_rpc "$PWD" current-rpc
python3 bench/rpc.py "$run/current-rpc" "$run/timing" --before "$run/before-rpc"
```

For allocation counts, replace only `pbrs-grpc` in a copy of the baseline.
The client and Tonic server both run the instrumented baseline binary.

```sh
cp -R "$run/rpc-base" "$run/rpc-counts"
git archive HEAD pbrs-grpc | tar -x -C "$run/rpc-counts"
(
  export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
  build_rpc "$run/rpc-base" before-counts-rpc --features allocation-counts
  build_rpc "$run/rpc-counts" current-counts-rpc --features allocation-counts
)
python3 bench/rpc.py "$run/current-counts-rpc" "$run/counts" \
  --before "$run/before-counts-rpc" --allocations
```

To compare just the current server with Tonic, omit `--before` and its
argument. For the CPU placement check, use the two timing executables
saved above and select two permitted CPUs per endpoint.

```sh
for binary in "$run/before-rpc" "$run/current-rpc"; do
  cat > "$binary.pinned" <<'SCRIPT'
#!/usr/bin/env bash
set -eu
case "$1" in
    load-server) cpus=1,2 ;;
    load) cpus=3,4 ;;
    *) exit 1 ;;
esac
exec taskset -c "$cpus" "${0%.pinned}" "$@"
SCRIPT
  chmod +x "$binary.pinned"
done
python3 bench/rpc.py "$run/current-rpc.pinned" "$run/pinned" --before "$run/before-rpc.pinned"
python3 bench/rpc.py "$run/current-rpc.pinned" "$run/eight" --before "$run/before-rpc.pinned" \
  --replies 8 --calls 98304
```

### Read streaming results

One RPC finishes when the client has received every reply and the final
status. Throughput counts completed calls per second. Multiply by the
number of replies to compare message rates. Latency covers the entire call.
Server CPU covers the client run. Client CPU includes process startup.

The allocation run compares 1,024 and 2,048 calls, or 256 and 512 calls for
128 replies. For each counter, divide the change by the additional calls.
This removes fixed startup costs. Requested bytes measure allocation traffic,
which can differ substantially from live memory.

[Current results](README.md) · [Qualification requirements](../benchmark-contract.md) · [Older studies](../benchmarks-history.md)
