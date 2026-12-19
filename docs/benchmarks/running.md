# Run the benchmarks

Use a clean clone with Git history, Python 3.11+, Rust 1.100, GCC 14,
CMake and `protoc` 35.1 on Linux. Start from the repository root at the
revision that publishes the [tables](README.md). Use the pinned checkouts
below to rebuild each comparison. Keep the machine idle.
Use one core for codec tests and two disjoint CPU sets for RPCs.

## Inspect the published data

These commands need only Python. Use Bash for all commands on this page.
Omit `--cases` to count wins by operation. Each ratio uses matched blocks.

```sh
data=docs/evidence/recovered-comparison-20261219
python3 bench/tables.py kernel "$data/kernel.csv.gz" --cases
for suite in packed shuffled; do
  python3 bench/tables.py "$suite" "$data/$suite.csv" --blocks 6 --cases
done
for run in final-prost final-pbrs candidate-prost candidate-pbrs room-matrix; do
  python3 bench/tables.py rpc "$data/$run.csv"
done
python3 bench/tables.py rpc "$data/room-longer.csv" --blocks 12 --replies 64
```

## Prepare a rerun

```sh
run=$(mktemp -d)
core=3
base=b9cba930c76e5b804f35cc17a978ac4ef580233e
git cat-file -e "$base^{commit}" || git fetch origin "$base"
```

## Google wire kernel

The [driver](../../bench/kernel.sh) uses the same schema and benchmark
source for both Rust kernels, adapting each with its own proxy hooks.
It also builds Google Rust upb, C upb from that crate and the pinned
v35.1 C upb FASTTABLE decoder. Both C builds use `-O3 -DNDEBUG`.

```sh
git worktree add --detach "$run/wire" 8839b7a0
(cd "$run/wire" && BUILD_ONLY=1 bash bench/kernel.sh "$run/kernel" "$base")
taskset -c "$core" python3 bench/kernel/compare.py "$run/kernel"
python3 bench/tables.py kernel "$run/kernel/raw.csv"
```

Each process warms up 16 batches and times 256 more, including destruction.
Divide `cpu_ns` by `256 × batch`. Batch percentiles cover the whole batch.
Each build gets each position twice in ten blocks. Divide allocation counts
in `alloc.csv` by `batch`. The C counts cover arena requests. The Rust
allocator cannot observe Google's C arena.

Batch `parse_edit` replaces the first bytes value with the empty string,
including an already empty value on `empty1024`. Drivers check the edited
serialization before timing. `scan` visits every payload byte on a reused
message. For mixed records, `read` visits one selected field, `tree` requests
mutable access, `eq` compares materialized messages, `view` compares fresh
messages and `forward` parses and serializes in one iteration.

## Message codecs

Build the same [fixture driver](../../tests/proof/codec_benchmark/README.md)
against both runtimes. Use separate timing and allocation executables.

```sh
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
git worktree add --detach "$run/previous" "$base"
git worktree add --detach "$run/codec" 7e037541
git archive 7e037541 tests/proof/codec_benchmark | tar -x -C "$run/previous"
build_codec() {
  local manifest="$1/tests/proof/codec_benchmark/Cargo.toml"
  local target="$run/codec-$2"
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$target"
  cp "$target/release/pbrs-codec-proof" "$run/$2-cpu"
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$target" --features allocations
  cp "$target/release/pbrs-codec-proof" "$run/$2-counts"
}
build_codec "$run/previous" before
build_codec "$run/codec" current
for suite in packed shuffled; do
  taskset -c "$core" python3 tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 6 --samples 2 --shipping "$run/current-cpu" --allocations "$run/current-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 6
done
```

Every shuffled sample cycles through 128 deterministic permutations of
one set of values. Compare builds within a case. Cycling through messages
also changes the input footprint.

## gRPC

The [loopback driver](../../bench/rpc.py) uses separate endpoint processes.
The published comparison uses `8839b7a0` against `8b9cd665`. The baseline
adds diagnostics to the recovered code. Timing builds omit counters.
The other builds reproduce the rejected whole-write experiment and its
controls. See the [file index](../evidence/recovered-comparison-20261219).

```sh
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
build_rpc() {
  local src="$run/src-$2" target="$run/target-$2"
  git worktree add --detach "$src" "$1"
  cargo build --locked --release --manifest-path "$src/rpc-bench/Cargo.toml" \
    --target-dir "$target" "${@:3}"
  cp "$target/release/rpc-bench" "$run/$2"
}
build_rpc 8b9cd665 before-rpc
build_rpc 51195f6b room-rpc
build_rpc 8b9cd665 copy-client --features copy-counts
build_rpc 22be6a32 candidate-rpc
build_rpc 5f938750 reviewed-rpc
build_rpc 8839b7a0 final-rpc
for build in final candidate; do
  for codec in pbrs prost; do
    python3 bench/rpc.py "$run/$build-rpc" "$run/$build-$codec" --before "$run/before-rpc" \
      --cpus 1,2 3,4 --blocks 6 --warmup-rpcs 8 --native-codec "$codec"
    python3 bench/tables.py rpc "$run/$build-$codec/samples.csv" --check-runs
  done
done

rpc_matrix() {
  python3 bench/rpc.py "$run/room-rpc" "$run/$1" --before "$run/before-rpc" \
    --cpus 1,2 3,4 --blocks 6 "${@:2}"
}
rpc_matrix timing --warmup-rpcs 8
python3 bench/tables.py rpc "$run/timing/samples.csv" --check-runs
for mode in plain tls gzip noise; do
  opts=()
  if [[ $mode != plain ]]; then opts+=("--$mode"); fi
  rpc_matrix "large-$mode" --first-response --bytes 131072 --replies 64 \
    --calls 36 --in-flight 4 --warmup-rpcs 4 "${opts[@]}"
  python3 bench/tables.py rpc "$run/large-$mode/samples.csv" --replies 64 --check-runs
done
python3 bench/rpc.py "$run/room-rpc" "$run/long" --before "$run/before-rpc" \
  --cpus 1,2 3,4 --blocks 12 --first-response --bytes 131072 --replies 64 \
  --calls 216 --in-flight 4 --warmup-rpcs 12
python3 bench/tables.py rpc "$run/long/samples.csv" --blocks 12 --replies 64 --check-runs
for cell in '4096 128 8' '65536 128 2' '131072 64 4' '32768 64 4' '262144 64 4'; do
  read -r size replies flight <<<"$cell"
  rpc_matrix "copy-$size" --copy-client "$run/copy-client" --first-response \
    --bytes "$size" --replies "$replies" --in-flight "$flight" --calls 36
done
for mode in tls gzip noise native; do
  opts=("--$mode")
  if [[ $mode == native ]]; then opts=(--noise --native-codec pbrs); fi
  rpc_matrix "copy-$mode" --copy-client "$run/copy-client" --first-response \
    --bytes 131072 --replies 64 --in-flight 4 --calls 36 "${opts[@]}"
done

# Repeat the 128 KiB case after the upload and wakeup fixes.
reviewed() {
  python3 bench/rpc.py "$run/reviewed-rpc" "$run/$1" --before "$run/before-rpc" \
    --cpus 1,2 3,4 --blocks 6 --first-response --bytes 131072 --replies 64 \
    --in-flight 4 "${@:2}"
}
reviewed edge-large --calls 72 --warmup-rpcs 4
reviewed edge-copy --calls 36 --copy-client "$run/copy-client"
python3 bench/tables.py rpc "$run/edge-large/samples.csv" --replies 64 --check-runs
data=docs/evidence/recovered-comparison-20261219
for build in reviewed final; do
  python3 "$data/fixed.py" "$run/before-rpc" "$run/$build-rpc" "$run/$build-fixed"
done
python3 "$data/fixed.py" "$run/before-rpc" "$run/final-rpc" "$run/upload-long" --uploads

for peer in native tonic; do
  python3 "$data/offered.py" "$run/before-rpc" "$run/final-rpc" \
    "$run/matched-$peer" --client "$peer"
done

# Count dropped offers separately. These runs deliberately exceed capacity.
python3 docs/evidence/recovered-comparison-20261219/offered.py \
  "$run/before-rpc" "$run/room-rpc" "$run/overload"

# Both original runs stopped at the first incomplete cell.
rpc_matrix small-queue --first-response --replies 4 --in-flight 128 \
  --rate 6500 --calls 10240 --warmup-rpcs 32
python3 bench/rpc.py "$run/reviewed-rpc" "$run/offers" --before "$run/before-rpc" \
  --cpus 1,2 3,4 --blocks 6 --first-response --replies 4 --in-flight 1024 \
  --rate 6500 --calls 10240 --warmup-rpcs 32
```

### Read streaming results

One call finishes when the client receives the last reply and status.
Multiply RPC/s by replies per call to compare message rates. Compare
throughput within the same block. Fix the opposite endpoint for a
single-endpoint comparison.

Change the CPU numbers together. The script reverses order on
alternate blocks and swaps CPU sets after each pair. `--check-runs` needs
the local process logs. Omit it to check downloaded CSVs. Client CPU includes
process startup. Both endpoints include warmup in CPU totals. The RPC driver
stops at the first missing or unsuccessful call. The offered-load script
records these failures and omits their latency percentiles. A short block of
36 calls can show copying and throughput variation but cannot establish p99.
For allocation diagnostics use separate `allocation-counts` binaries with
`--allocations`. The script subtracts each endpoint's startup cost using
two call counts. Requested bytes measure allocation traffic. Measuring
retained memory requires a separate heap profile.

[Current results](README.md) · [Qualification requirements](../benchmark-contract.md)
