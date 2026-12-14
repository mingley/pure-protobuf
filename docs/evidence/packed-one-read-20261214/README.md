# Reading one packed integer in Rust

**Keep the current decoder.** This is PK-04ao, a local dev-loop study on
`c910c5389a97f533c8d4893877b2cc126265582a`. None of the three patches
below is in the runtime. The fastest first read made repeated access
much slower. The other two left the allocation count unchanged and
failed to speed up the single-ID read from a borrowed slice.

To see one operation, run the [case reader](case.py) from the repository
root. Use `--help` for the complete list. No compilation is needed.

```sh
study=docs/evidence/packed-one-read-20261214
python3 -B "$study/case.py" read1
python3 -B "$study/case.py" cached256
python3 -B "$study/stages.py"
```

On one Linux x86-64 host, the current Rust bindings ran at **0.67–0.68×
Prost** by CPU for one ID and **0.70–0.73×** for four IDs on a slice.
**Six of 40** operations consistently reached 3× on paired CPU and
elapsed time. **21 trailed Prost** in all three comparisons. The two
large read-clone-read cycles crossed 3× in one comparison only. The
cases emphasize small and cached reads. Compare separately with the
[53-case batch study](../packed-prefix-20261214/README.md). Neither
matrix covers gRPC, reflection or direct C/C++ speed.

## Where the 344 bytes go

`Rpc32` contains a scalar ID and eight other fields. `Ids32` contains
only the packed list. Both hold the same value `[1]` in this example.
The [probe](stages.rs) reads each through its generated API. Each cell
counts requests / bytes. Reallocations count their full new sizes.
These are cumulative requests per operation, independent of the
message's stack size and how much memory remains live.

| Message and peer | Parse | First sum | Next sum | Clone after reading | Append to clone | Serialize original |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `Rpc32` pbrs | 2 / 328 | 1 / 16 | 0 / 0 | 3 / 332 | 1 / 16 | 2 / 11 |
| `Ids32` pbrs | 1 / 104 | 1 / 16 | 0 / 0 | 2 / 108 | 1 / 16 | 2 / 11 |
| Either with Prost 0.14.4 | 1 / 16 | 0 / 0 | 0 / 0 | 1 / 4 | 1 / 16 | 1 / 3 |

The [saved rows](base-stages.csv) agree for a borrowed slice and a
clone of an already shared `Bytes`. With four IDs the slice needs another
24-byte allocation in pbrs. Shared input avoids it. Preparing that
shared input is outside the measurement.

1. **224 bytes for the group.** [Field placement](../../../src/codegen/naming.rs)
   puts the eight fields together in a `Box<Rpc32Cold>`. Parsing just
   the packed field brings the whole group into existence. The parent
   itself measures 32 bytes against 240 for Prost. A previous
   [direct field experiment](../packed-sparse-storage-20261214/README.md#alternatives)
   increased the parent size and slowed empty reads.
2. **104 bytes for the packed field.** The [runtime](../../../src/packed.rs)
   keeps the first run and the decoded and encoded caches behind an
   eight-byte handle. Both `Ids32` parents measure 24 bytes.
3. **16 bytes for four `i32` slots.** The [getter](../../../src/codegen/messages.rs)
   asks for a view. Its first use populates the vector. Subsequent
   reads reuse it. [When to call the getter](../../benchmarks.md#when-does-ids-allocate)
   depends on whether you need those values at all.

In the [base profile](base-1000.svg), growing the first vector took
110 of the 1,034 simulated instructions in `read1`. Parsing alone
took 659 and requested 328 bytes. The full read includes parse, sum
and drop. The [stage check](stages.py) validates 64 rows per build
and compares matching totals with the independent allocation batches.

## Why each alternative stopped

Ratios here divide base CPU time by trial CPU time. Above one favors
the trial. The two numbers are for CPUs 4 and 2. Each row covers
`read1` on a borrowed slice.

| Trial | Simulated instructions | Calls / bytes | Base / trial | Prost / trial |
| --- | ---: | ---: | ---: | ---: |
| [Typed lookup](typed/variant.patch.gz) | [709](typed/trial-1000.svg) | 2 / 328 | 1.625 / 1.620 | 1.136 / 1.109 |
| [One-byte branch](direct/variant.patch.gz) | [952](direct/trial-1000.svg) | 3 / 344 | 0.983 / 0.990 | 0.666 / 0.672 |
| [First value before allocation](first/variant.patch.gz) | [959](first/trial-1000.svg) | 3 / 344 | 1.002 / 0.993 | 0.671 / 0.668 |

- **`typed`** returned a view into a constant table for a validated
  one-byte `int32`. The first read allocated nothing after parsing.
  Serialization then requested 27 bytes in three calls instead of 11
  in two, erasing the saving for read-and-send. Seventeen cases exceeded
  the [1% codec work limit](../../../bench/devloop/src/main.rs).
  `cached256` rose from 640 to 1,304 instructions and used 79–86%
  more CPU. This experiment added a getter hook to the codec trait.
  It differs from the [earlier table of encoded bytes](../packed-sparse-input-20261214/README.md#losses-and-rejected-changes).
- **`direct`** initialized an empty vector with four slots for exactly
  one complete byte. It preserved all allocation counts and reduced
  `read1` instructions by 7.93%. In [longer checks](direct/controls.json.gz)
  `read1` still used 0.5–1.1% more CPU. Shared reads ran 1.034–1.037×
  as fast. The initial slowdowns in `cached16` and `read256` did
  not repeat above 1% on both CPUs.
- **`first`** decoded one complete value before reserving four slots for
  a short run under 16 bytes. No work metric rose. In [longer checks](first/controls.json.gz)
  shared reads of one ID ran 1.07–1.08× as fast and borrowed reads of
  four ran 1.03× as fast. But the target `read1` took 0.9–1.1% more
  CPU and forwarding the populated 16-ID message took 2.4–5.0% more.
  Editing after a read also took 0.8–1.9% more. The same binaries were
  reused for the longer checks. These timings alone cannot identify
  the cause of a slowdown in an otherwise unchanged path.

Individual elapsed times in ns include the timer, which measured
20 ns at p50 and 31–40 ns at p99. Compare these with the paired
batch medians above, especially for very small operations.

| Case | CPU | Base p50 / p99 | Trial p50 / p99 | Prost linked with trial p50 / p99 |
| --- | ---: | ---: | ---: | ---: |
| `typed read1` | 4 | 80 / 160 | 60 / 120 | 70 / 110 |
| `typed read1` | 2 | 80 / 180 | 60 / 130 | 70 / 110 |
| `typed cached256` | 4 | 60 / 110 | 110 / 151 | 60 / 110 |
| `typed cached256` | 2 | 60 / 110 | 100 / 190 | 60 / 110 |
| `direct read1` | 4 | 80 / 161 | 80 / 160 | 70 / 100 |
| `direct read1` | 2 | 80 / 160 | 80 / 160 | 70 / 100 |
| `first read1` | 4 | 80 / 160 | 80 / 160 | 70 / 111 |
| `first read1` | 2 | 80 / 170 | 80 / 150 | 70 / 110 |
| `first read4` | 4 | 91 / 191 | 90 / 200 | 70 / 140 |
| `first read4` | 2 | 100 / 191 | 90 / 190 | 70 / 140 |
| `first fullforward16` | 4 | 451 / 671 | 461 / 661 | 611 / 1663 |
| `first fullforward16` | 2 | 451 / 661 | 461 / 761 | 611 / 1552 |

## Replay

Run the saved measurements with Python 3.12. The [comparison](compare.py)
checks 16 blocks per CPU against the recorded iteration counts and
binary hashes. Each run prints the cases that reached 3× or trailed
Prost in its last eight lines.

```sh
study="$PWD/docs/evidence/packed-one-read-20261214"
for version in typed direct first; do
    python3 -B "$study/stages.py" --results "$study/$version"
    python3 -B "$study/compare.py" --results "$study/$version" | tail -8
done
python3 -B "$study/recheck.py" --results "$study/direct"
python3 -B "$study/recheck.py" --results "$study/first"
```

To rebuild one comparison, choose `typed`, `direct` or `first`. Start
with a new directory each time. Use the pinned Git history, Rust
1.100.0, protoc 35.1 and Valgrind 3.24 on Linux. Set `second_cpu` to
an allowed CPU other than the highest one.

```sh
(
    set -eu
    version=first
    second_cpu=2
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/build.sh" "$version"
    cd samples
    python3 -B "$study/compare.py" --profile base
    python3 -B "$study/compare.py" --profile trial
    python3 -B "$study/stages.py" --results "$PWD"
    python3 -B "$study/compare.py" --capture "$second_cpu"
    if [ "$version" != typed ]; then
        python3 -B "$study/recheck.py" --capture
    fi
)
```

The [builder](build.sh) reuses the [schema and generated operations](../packed-prefix-20261214/README.md#inputs-and-comparisons).
The [consumer](../../../tests/proof/codec_benchmark/Cargo.toml) pins
Prost and prost-build 0.14.4 and uses ThinLTO and one codegen unit.
Both readers validate identical inputs and produce owned messages.
Shared cases start with the same cloned `Bytes` handle. The consumer
checks sums, canonical bytes, clone independence and edited output
outside timing. `cached` sums an already read message. `readsend` and
`readedit` read before writing a fresh vector, with the latter appending
99. `cycle` parses, sums, clones, drops the source and sums the clone.
`parse` and `clone` can defer reading. Their timings do not cover a full read.

On an AMD EPYC 9V74, CPU 2 used four times the CPU 4 iteration counts.
Each case warms up 32 times. Peer and build order alternate within
shuffled pairs. Ratios use the faster linked Prost in each block on
each clock. A case reaches 3× only on both clocks and CPUs. A loss
means at least one clock trailed on each CPU. Linked Prost shifted by
over 2% in 7–17 cases per capture. Avoid ranking close results.
[Longer runs](recheck.py) alternated 24 pbrs pairs on each CPU at six
times the CPU 4 iteration counts. No throttle events were recorded.

Separate allocation binaries count full requested sizes twice over
500 operations. Callgrind subtracts two runs of 500 and 1,000
operations for `Rpc32`, or 8 and 16 for `Batch`. Divide by the extra
iterations for instructions per operation. Each [work row](base-work.json)
contains the lower iteration count, both instruction totals and both
allocation totals. Tails use 1,024 individual samples per case, build,
peer and CPU, with nearest-rank percentiles. No retained-heap, lock
or syscall measurements. This is one host and one set of binaries.

## Compatibility

The [public test](../../../tests/repeated_storage.rs) exercises
`PackedCodec::decode` on every one-byte input for `int32`, `int64`,
`uint32`, `uint64`, `sint32` and `sint64`. It covers new and reserved
vectors, appending after the first value and a truncated suffix.

```sh
cargo test --locked -p pbrs --test repeated_storage single_byte_packed_integers
```

For the generated [peer check](peers.rs), [Python upb 7.35.1 and
protoc 35.1](peers.py) agreed on 768 values and 768 rejections.
Both Rust input APIs matched every result and the canonical bytes.
The [getter probe](check.rs) checks a second read, cloning, editing
and serialization. Run in a scratch checkout with `study` from above.

```sh
(
    set -eu
    test ! -e tests/prefix_peers.rs
    test ! -e tests/read_probe.rs
    PBRS_PACKED_ORACLE=$(mktemp)
    export PBRS_PACKED_ORACLE
    trap 'rm -f "$PBRS_PACKED_ORACLE" tests/prefix_peers.rs tests/read_probe.rs' EXIT
    python3 -B "$study/peers.py" > "$PBRS_PACKED_ORACLE"
    cp "$study/peers.rs" tests/prefix_peers.rs
    cat tests/repeated_storage.rs "$study/check.rs" > tests/read_probe.rs
    cargo test --locked -p pbrs --test prefix_peers
    cargo test --locked -p pbrs --test read_probe -- --exact --nocapture one_byte_int32_read_clone_append
)
```

At test commit `de85097a7361b5803aa851b352b79209556c8fcc`, the
[Google v35.1 runner](conformance.json) passed 5,631 binary and JSON
cases plus 909 text cases in each of two required and one recommended
runs through Edition 2023. All 13 bundled files matched. Stable passed
384 focused tests, Rust 1.85.0 passed 335 and the no-default build passed
18 storage tests. The embedded check, formatting, Clippy and offline
cargo-deny passed. These gates apply to the unchanged runtime and new
test. No full Edition 2024, Miri or transport run for these experiments.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
```

## Next experiment

The 224-byte group is the largest request. Measure its CPU cost
before changing the layout. The current `Ids32` probe measures
allocations only and uses field 1. Add a one-field comparison with
the same field number as `Rpc32` (6) so the bytes match exactly.
Time empty input, one ID and four IDs with both owners. Keep first
access, cached sums, editing after a read, cloning and full forwarding
separate. Rebuild independently if a control moves despite unchanged
instruction and allocation counts.
