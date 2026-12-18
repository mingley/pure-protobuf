# Run the benchmarks

Use Linux, Rust 1.100, Python 3, GCC and `protoc` 35.1. Run from the
repository root on an idle machine. The commands below share one shell.
Set `core` to a CPU you can use. Leave RPCs free to use multiple cores.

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

The [loopback driver](../../bench/rpc.py) runs one server and one client
in separate processes. It stops on an error or an incomplete run. Use the
release build for timing, then rebuild with counters for allocations.

```sh
manifest=rpc-bench/Cargo.toml
cargo build --release --locked --manifest-path "$manifest" --target-dir "$run/rpc"
python3 bench/rpc.py "$run/rpc/release/rpc-bench" "$run/timing"
CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --release --locked --manifest-path "$manifest" \
  --target-dir "$run/rpc" --features allocation-counts
python3 bench/rpc.py "$run/rpc/release/rpc-bench" "$run/counts" --allocations
```

To include the previous server, build the same profile at `$base` in a
second directory. Pass its executable as `--before /path/to/rpc-bench`.
Keep the instrumented and timing binaries separate. Both drivers retain
endpoint logs beside `samples.csv`.

To reproduce the CPU placement check, save the two timing executables as
`$run/before-rpc` and `$run/current-rpc` before building with counters.
Select two permitted CPUs per endpoint.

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
