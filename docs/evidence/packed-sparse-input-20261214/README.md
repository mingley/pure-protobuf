# One packed ID before a large batch

A sensor sends ID 7 and 16,384 readings. Does the order of the fields
matter? Both orders give the same values. With the ID first, the old
slice parser copied the entire input for a single byte, then copied the
readings. [Try the example](../../benchmarks.md#parse-a-small-id-before-a-large-batch)
with the updated runtime.

**PK-04am · dev-loop · generated Rust bindings.** Compare
`5cb5db3fd3a12eb03af71936c88928141d308b2f` with
`77e9d382842fa38d1ab3b7ffa34e52a71f0f5b3b`. The [generated Batch](batch.rs)
full read ran **1.23× as fast as base** and **3.96–4.00× as fast as
Prost** by CPU. Reading, cloning and reading the copy just crossed
3× on paired medians. Its individual median latency still missed 3×.

**18 of 35** cases reached 3× on paired CPU and elapsed time, up
from 17. **Six still lost** to Prost. The matrix includes deferred
reads, is weighted toward this specific change and differs from the
[empty-run matrix](../packed-empty-wire-20261214/README.md). Treat
the two sets separately. No gRPC or direct C/C++ speed is measured here.

## Where the second copy went

The [sibling probe](../packed-empty-wire-20261214/sibling.rs) uses
`TestAllTypesProto3`. It sends an empty packed run, then ID 7, and
64 KiB of packed `sfixed32`. The generated parser skips that empty run
before looking up the group. The table counts allocator requests and
requested bytes during parse, including any reallocation at full size.

| Input | ID order | Before | After |
| --- | --- | ---: | ---: |
| Borrowed slice | First | 5 / 131,920 | 4 / 66,352 |
| Borrowed slice | Last | 5 / 66,376 | 5 / 66,376 |
| Shared `Bytes` | Either | 5 / 66,376 | 5 / 66,376 |
| Empty run only plus readings | Either, both owners | 3 / 66,248 | 3 / 66,248 |

The [runtime](../../../src/packed.rs) now validates the one byte and
keeps it in the existing field allocation. A private `PackedRun` holds a
byte or an ordinary `Wire` window. `PackedI64` still measures 8 bytes
with a 104-byte box in this build. No new unsafe code or dependency.
The optimization applies to the first nonfinal one-byte run when the
caller has no backing wire yet. The old paths handle later runs, shared
input, a final payload and the existing offset check above `u32::MAX`.
We inspected that limit without allocating a 4 GiB fixture.

The [base flamegraph](base-1000.svg) of `batchparse65536` shows two
`Wire::from_slice` calls at 65,747 simulated instructions each. [After
the change](trial-1000.svg) only the readings need that copy.
The [base](base-profile.json) and [new](trial-profile.json) totals agree
with the short Callgrind windows. The inherited profile's three
specialized wire counters are zero in this workload.

## Generated Batch results

The benchmark schema has four fields and lower fixed costs than
`TestAllTypesProto3`. Each row compares base → new. The last two
columns give median paired CPU ratios on logical CPUs 4 / 2. Above 1
favors the new code.

| Case | Requests | Bytes | Simulated instructions | Base / new | Prost / new |
| --- | ---: | ---: | ---: | ---: | ---: |
| `batchread65536` | 6 → 5 | 196872 → 131312 | 238263 → 172142 | 1.23 / 1.23 | 3.96 / 4.00 |
| `batchcycle65536` | 10 → 9 | 262620 → 197060 | 343897 → 277769 | 1.12 / 1.13 | 3.03 / 3.02 |
| `batchsplitread65536` | 6 → 5 | 196880 → 131312 | 238514 → 172311 | 1.26 / 1.24 | 4.03 / 3.98 |
| `batchread4096` | 6 → 5 | 12552 → 8432 | 6147 → 5259 | 1.15 / 1.15 | 3.72 / 3.73 |
| `batchread128` | 6 → 5 | 648 → 496 | 2042 → 1731 | 1.24 / 1.24 | 1.11 / 1.09 |
| `batchparse65536` | 4 → 3 | 131320 → 65760 | 132790 → 66703 | 1.93 / 1.96 | 14.56 / 14.83 |
| `batchforward65536` | 7 → 6 | 196887 → 131327 | 199793 → 133678 | 1.50 / 1.53 | 11.54 / 11.55 |
| `batchedit65536` | 7 → 6 | 196888 → 131328 | 200070 → 133786 | 1.48 / 1.49 | 11.24 / 11.42 |

The high parse ratio includes deferring work. Only `read` and `cycle`
require every reading as a number. Even after removing the copy, the
64 KiB read requested 240 bytes more than Prost (14 requests for 131,072
bytes). The 128-byte read still requested 496 bytes to Prost’s 256.
Changing the readings to a 64 KiB `bytes` field lets that field use
the parent. The parser still requested 65,664 bytes in two allocations.

Individual elapsed times in ns include the clock. Each cell gives
p50 / p99 from 4,096 samples. Prost here is linked with the new build.

| Operation | CPU | Base | New | Prost |
| --- | ---: | ---: | ---: | ---: |
| Full read, 64 KiB | 4 | 6339 / 10876 | 5177 / 7672 | 21092 / 49174 |
| Full read, 64 KiB | 2 | 6339 / 10596 | 5178 / 9564 | 21032 / 48203 |
| Cycle, 64 KiB | 4 | 10255 / 33500 | 9094 / 21672 | 24086 / 79359 |
| Cycle, 64 KiB | 2 | 10266 / 27120 | 9093 / 29264 | 24016 / 63696 |

The cycle p99 got worse on CPU 2. The timer alone measured 20 / 31 ns
in both captures, a material cost for the smallest cases.

## Losses and rejected changes

- Against Prost, `read1` reached 0.60–0.61×, `read4` about 0.73×
  and `shareread1` about 0.54×. The packed field ends the input.
  `read1` still requested 368 bytes across four allocations. Prost
  requested 16 in one. `mixed16`, `sharemixed16` and `fullmixed16`
  also trailed at 0.67–0.85×.
- Against base, `fullforward16` and `fulledit16` took about 1.2–1.6%
  more CPU. In [24 longer pairs](controls.py) on each CPU, forwarding
  remained 1.1% and 1.4% slower. Editing was within 1% both times.
  `shareread1` took 2.7% more CPU on CPU 4 in those longer checks
  and stayed within 1% on CPU 2. The large full read remained 1.23×
  as fast on both.
- The [codec work comparison](../../../bench/devloop/src/main.rs)
  uses simulated instructions, allocation counts and requested bytes
  here. `batchread65536` cuts instructions 27.75% and saves one request.
  No case exceeds the 1% work regression limit. The largest increase
  is +0.90% in `shareread1` instructions. The forwarding time cost above
  remains open. No syscall, lock or retained-heap measurements.
- A [static one-byte table](static/variant.patch.gz) also removed the
  copy. It raised clone work from 470 to 485 instructions (+3.19%).
  The chosen code uses 469. An [extended version](extended/variant.patch.gz)
  also skipped empty payloads and held the last byte inline. That
  improved `read1` work but raised instructions by 1.35–2.38% in
  seven other cases. We stopped both after work comparisons, before
  collecting timings.

## What the cases do

The [builder](build.sh) adds a `Batch` message to the pinned
[codec fixture](../../../proto/codec_cases.proto). A suffix counts
sibling payload bytes. Normally `ids` contains 7 and `samples` counts
up from zero in packed `sfixed32`. `reverse` sends samples first.
`wide` uses 300, `empty` inserts an empty ID run before 7 and `split`
adds another run with 9 after the samples. `body` replaces the samples
with a `bytes` field and `times` replaces them with packed int32 fives.

Other cases use [Rpc32](../packed-empty-wire-20261214/consumer.rs).
The suffix counts IDs cycling through 1–127. `split` sends eight
equal runs. `mixed` inserts an empty run between each pair. `full`
populates all eight siblings. `fullsend1` sends one empty run followed
by the populated siblings. `share` passes a clone of shared `Bytes`
to both decoders. The others pass the same borrowed slice.

Both decoders validate inputs. Before timing we check sums, canonical
output, edits and independent clones against Prost. `parse` parses and
drops, `read` also sums the values. `forward` and `send` parse and
serialize to a fresh vector. `edit` also appends 99 before writing.
`clone` copies and drops a previously parsed unread message. `cycle`
parses, reads, clones, drops the source, reads the copy and drops it.
A lazy parse or unread clone can leave packed values encoded. These
inputs have no unknown fields.

[Capture and replay](compare_runs.py) use 16 shuffled paired blocks per
CPU, alternating build and peer order with 32 warmup iterations.
CPU 2 uses four times the CPU 4 batch sizes. The final table compares
the faster of the two linked Prost timings in each block to each pbrs
build, separately for process CPU and elapsed time. Reaching 3×
requires median paired ratios of at least 3 on both clocks and CPUs.
A loss means at least one clock trailed on each CPU. The linked Prost
measurements differed by over 2% in 9 and 8 cases respectively.
Neither capture recorded CPU throttling. The extra control run used
six times the CPU 4 batch sizes on both CPUs with the same executables.

Tails use separate nearest-rank samples. A separate counting executable
records two sets of 500 iterations. Callgrind uses differences of 8
and 16 iterations for large Batch operations, 500 and 1,000 for Rpc32,
divided by the extra iterations. The flamegraphs use 1,000 iterations.

## Replay

From the checkout root, run these commands to read the saved results.
The last eight lines of the first report name the wins and losses.

```sh
study="$PWD/docs/evidence/packed-sparse-input-20261214"
python3 -B "$study/compare_runs.py"
python3 -B "$study/controls.py"
python3 -B "$study/compare_runs.py" --variant static
python3 -B "$study/compare_runs.py" --variant extended
```

Rebuild with the pinned Git history. We used Linux x86-64 on AMD EPYC
9V74, Rust 1.100.0, ThinLTO with one codegen unit, Prost and prost-build
0.14.4, protoc 35.1, Valgrind 3.24 and Python 3.12. Choose a second
allowed CPU other than the highest one in place of 2.

```sh
(
    set -eu
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/build.sh" trial
    cd samples
    python3 -B "$study/compare_runs.py" --profile base
    python3 -B "$study/compare_runs.py" --profile trial
    python3 -B "$study/compare_runs.py" --capture 2
    python3 -B "$study/controls.py" --capture
)
```

For either discarded variant, start in a new directory, replace `trial`
in the build command with `static` or `extended`, keep both `--profile`
steps and finish with `python3 -B "$study/compare_runs.py" --work`.

## Correctness and compatibility

The regression test failed on base with 131,920 requested bytes. It
checks ownership after overwriting the input, editing a clone and
parsing a large `bytes` sibling. The internal test checks the caller’s
empty, private and shared wire slots, all 256 payloads, custom codec
validation and first-read behavior.

```sh
cargo test --locked -p pbrs --test repeated_storage one_byte_packed_run
cargo test --locked -p pbrs --lib nonfinal_single_byte_runs
```

For each possible byte, [protoc 35.1 and Python upb 7.35.1](peers.py)
read an ID, a fixed sample and another ID. Both agreed on 128 canonical
outputs and 128 rejections. Both [generated Rust input APIs](peers.rs)
matched them. Reproduce with the versions above in a scratch checkout,
using `study` from [Replay](#replay).

```sh
(
    set -eu
    test ! -e tests/sparse_peers.rs
    test ! -e tests/sibling_probe.rs
    PBRS_PACKED_ORACLE=$(mktemp)
    export PBRS_PACKED_ORACLE
    trap 'rm -f "$PBRS_PACKED_ORACLE" tests/sparse_peers.rs tests/sibling_probe.rs' EXIT
    python3 -B "$study/peers.py" > "$PBRS_PACKED_ORACLE"
    cp "$study/peers.rs" tests/sparse_peers.rs
    cargo test --locked -p pbrs --test sparse_peers
    cat tests/repeated_storage.rs "$study/../packed-empty-wire-20261214/sibling.rs" > tests/sibling_probe.rs
    cargo test --locked -p pbrs --test sibling_probe -- --exact --nocapture \
        empty_run_with_a_populated_sibling one_value_before_a_large_fixed_run
)
```

With [pinned Google sources](../../../vendor/google/SHA), cached
dependencies and the pinned runner, use the following commands.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
RUSTDOCFLAGS="-D warnings" cargo doc -p pbrs --locked --no-deps
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test documentation
```

On the runtime commit, all 13 generated files matched and the
[Google v35.1 runner](conformance.json) passed 5,631 binary and JSON
cases and 909 text cases per run across two required runs and one
recommended run through Edition 2023. Full Edition 2024 conformance
remains open. The [Rust compatibility test](../../../scripts/test-rust-out-shared.sh)
passed 248 tests in 19 upstream suites and one local suite with seven
documented exclusions. Stable passed 381 focused tests. Formatting,
Clippy and offline cargo-deny passed.

Rust 1.85 passed 332 tests. Seventeen storage tests passed without
default features. The alloc-only thumb build, rustdoc with warnings
denied and 13 codegen compatibility tests passed, including the fresh
offline cross-version gRPC consumer.
The joint timing executable grew by 256 bytes of `.text`, from 526,685
to 526,941. Check this build with `size -Ad samples/*.time`.

## Next experiment

Try `batchwideparse65536` first. ID 300 has a two-byte payload (`ac 02`)
and the parser still requests 131,320 bytes. Compare it with a packed
pair (`07 09`), a malformed two-byte run and an empty run before 7.
That last case still requires 131,328 bytes in `Batch`. Unlike the
grouped fields in the sibling probe, its inline field passes the empty
run to the runtime, which can populate the backing wire too early.

Measure a small inline payload in `PackedRun` that preserves the field
and box sizes. Check field order, already shared frames and a following
`bytes` field before expanding the size limit. Recheck first and
cached reads, clone cycles, forwarding and split runs. The earlier
[small storage trials](../packed-small-storage-20261213/README.md)
show the cost of making every read pay for a rare shape.
