# Forwarding packed fixed-width fields without a second buffer

**PK-14n · December 12, 2026 · local dev-loop.** A size query used to
copy the entire decoded field into a cache. For a 5 MB field received in
two runs, [the new bindings](https://github.com/mingley/pure-protobuf/commit/640fdd94cdad97dfeabcffeeacc18161decd08f3)
save 5 MB of allocation requests over [the baseline](https://github.com/mingley/pure-protobuf/commit/8cbf0f654fe52e396378e2253da385279a222a2a).
The first write into a reusable buffer went from slower than Prost 0.14.4
to faster in local tests. [Repeated writes](#repeated-writes) still miss
the 3× goal in many cases.

[Use it in Rust](../../benchmarks.md#forward-a-packed-field) ·
[Review the safety argument](../../unsafe-invariants.md) ·
[Check compatibility](#compatibility) · [Replay](#replay) ·
[Next experiment](#next-experiment)

## What changed

The [previous experiment](../packed-wire-merge-20261212/README.md)
reduced the cost of parsing several runs but exposed a loss when sizing
and forwarding them. Decoded values already have the right bytes on
little-endian targets. Borrowing them for both size and write should save
one allocation and one full payload copy, even after an edit.

The [generator](../../../src/codegen/encode.rs) uses the same nonempty
view for both operations. [The runtime](../../../src/packed.rs) prefers
validated wire bytes while they are still available. Otherwise it
borrows the current numbers. Only the six built-in fixed-width packed
codecs have this helper. The portable path retains byte-order conversion.
Frozen bindings, generic `Packed::packed_bytes` callers, custom codecs
and varints keep their previous behavior. Regenerate with the matching
runtime to benefit. The six changed generated Rust files shrink by
45,585 bytes in total. Binary size was unmeasured.

## Parsing and forwarding

Each row includes parsing a borrowed slice into a fresh message.
`write` also sizes and encodes into a preallocated vector. Allocation
figures include reallocations. Peak counts live requested bytes above
the starting point, excluding the input and reusable output.

| fixed32 words / runs, operation | Requests before → after | Bytes requested before → after | Peak bytes before → after | Prost requests / peak bytes |
|---|---:|---:|---:|---:|
| 256 / 8, parse | 5 → 5 | 2,040 → 2,040 | 1,128 → 1,128 | 7 / 1,024 |
| 256 / 8, write | 6 → 5 | 3,064 → 2,040 | 2,152 → 1,128 | 7 / 1,024 |
| 1,250,000 / 2, size | 4 → 3 | 12,500,120 → 7,500,120 | 10,000,104 → 7,500,120 | 20 / 8,388,608 |
| 1,250,000 / 2, write | 4 → 3 | 12,500,120 → 7,500,120 | 10,000,104 → 7,500,120 | 20 / 8,388,608 |
| 1,250,000 / 8, write | 6 → 5 | 14,375,120 → 9,375,120 | 10,000,104 → 5,000,104 | 20 / 8,388,608 |

For the two-run 5 MB write, [eight pairs](merge/samples.json) measured
median CPU costs of **2,924 µs before, 438 µs after and 2,555 µs for
Prost**. Elapsed medians were 2,922, 436 and 2,553 µs. The median
child process had 19,658 minor faults before and 8,801 after, including
setup. With [alternate glibc thresholds](merge/heap.json) the CPU medians
were 699, 454 and 2,584 µs. The magnitude depends heavily on allocation
and paging. Parse alone moved despite unchanged allocation counts.

Longer checks used 16 pairs on [CPU 4](merge/followup.json) and
[CPU 2](merge/repeat.json). Entries are medians of paired ratios of
**peer time / new time**. Higher is better for the new code.

| Write | Previous CPU, CPUs 4 / 2 | Prost CPU, CPUs 4 / 2 | Prost elapsed, CPUs 4 / 2 |
|---|---:|---:|---:|
| 16 words in one run | 0.99× / 0.98× | 3.28× / 3.17× | 3.28× / 3.17× |
| 256 words in eight runs | 1.16× / 1.12× | 3.36× / 3.35× | 3.37× / 3.35× |
| 5 MB in two runs | 6.59× / 6.82× | 6.01× / 6.09× | 6.08× / 6.10× |

The single-run timing slipped slightly in both longer checks. Its
instruction count fell from 2,088 to 2,033. Across all 60 default
[merge cases](../packed-wire-merge-20261212/merge.rs), 35 reached
median 3× Prost on both clocks and eight fell below parity on at least
one. All eight losses involved 16 packed int64 values. The same-binary
control deviated by over 2% on at least one clock in 14 cases. The
alternate allocator run covered only the 24 large fixed32 cases. All
24 exceeded 3× on both clocks, with ten noisy controls.

## Repeated writes

The [second consumer](../packed-loop-20261212/cycle.rs) builds a field
from a range, parses one run, or parses and edits the last value. It
checks the size once per batch and sends one, two or eight times into a
reused vector or a new owned vector per send. Both libraries get the
same ownership and validation requirements. A parsed field can stay
lazy in pbrs. These operations do not require reading every element.

| Words | [Default](cycle/samples.json) cases ≥3× Prost on both clocks | [Alternate glibc](cycle/heap.json) | Default cases below 0.98× previous on either clock |
|---|---:|---:|---:|
| 16 | 9/18 | unmeasured | 2 |
| 256 | 18/18 | unmeasured | 2 |
| 4,096 | 18/18 | 18/18 | 1 |
| 1,250,000 | 5/18 | 18/18 | 3 |

None of the default cases fell below Prost, but eight trailed the
baseline by more than 2% on at least one clock. Seven of those forwarded
an unedited run. At 16 words, two owned sends after parsing measured
0.97× the previous build. At 5 MB, one edit and one reusable send
measured just 1.07× Prost on CPU. It still requested 10,000,120 bytes.
The same-binary control exceeded 2% in 25/72 default and 9/36 alternate
cases. These batch medians cannot establish per-message tails, results
on other machines, transport performance or product-wide parity.

## Profile and rollback

[Before](merge/base.json) and [after](merge/trial.json) meet the
[local win rules](../../scoreboard.md#win-rules) for instructions
and allocations. The 256-word eight-run write fell from 5,270 to 4,464
Callgrind instructions (−15.3%). In the [before](merge/base.svg) and
[after](merge/trial.svg) flame graphs, generated `compute_size` fell
from 12,152 to 5,423 inclusive instructions (9.3% to 4.5% of
`merge::main`). `write_to` moved from 7,531 to 7,429 (5.7% to 6.2%).
The graphs include setup and verification.

Of 36 small merge cases the largest instruction increase was 0.09%.
All 36 small repeated-write cases used fewer instructions
([before](cycle/base.json), [after](cycle/trial.json), [Prost allocations](cycle/prost.json)).
No case increased allocation count, requested bytes or peak requested
bytes across either matrix. Revert on incorrect bytes, a failed safety
or compatibility check, loss of the allocation saving in the split
write regression or a reproducible primary instruction regression over
1%. The timing losses above need isolated repeats before promotion.

## Compatibility

The two [allocation regressions](../../../tests/repeated_storage.rs)
failed on the baseline. Sizing the merged field made one extra request.
An edit across the 16 KiB length boundary also caused another request.
Both now use zero additional requests for sizing and encoding into
sufficient capacity on little-endian targets. The
[forwarding example](../../benchmarks.md#forward-a-packed-field) ran
in a separate crate against split input, an edit and a cleared field.

Run these from the source checkout with the pinned protobuf inputs.
The clean build of `640fdd9` passed 345 tests on Rust 1.100.0, 284 on
1.85.0, ten storage tests without default features, the alloc-only
check, Clippy, all 13 regeneration comparisons and 248 shared tests
plus six shim tests. The [Google v35.1 conformance report](conformance.json)
records 5,631 binary/JSON successes and 909 text successes on each of
two required runs and the recommended run. The runner covers through
Edition 2023.

```sh
bash scripts/regen-generated.sh --check
cargo test --locked -p pbrs --lib --test codegen_compat --test differential_binary \
  --test google_shared --test runtime --test repeated_storage
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
```

Strict-provenance Miri passed all four focused tests on both targets.
The big-endian result is emulated. Native big-endian performance remains
unmeasured.

```sh
for target in x86_64-unknown-linux-gnu s390x-unknown-linux-gnu
do
  MIRIFLAGS=-Zmiri-strict-provenance cargo +nightly-2026-12-06 miri test --locked \
    --target "$target" -p pbrs --lib --test runtime -- \
    fixed_run_bytes_borrow_wire_or_initialized_values \
    fixed_runs_preserve_lazy_bytes_and_invalidate_caches_on_merge \
    packed_fixed_generated_writes_preserve_bits_through_edits \
    packed_fixed_custom_codec_controls_its_element_layout
done
```

## Replay

First inspect the checked-in data. This needs Python 3.11+ and no builds.
Each row prints the baseline, new code and Prost, followed by paired
ratios for the previous build, Prost and the same-binary control.

```sh
d=docs/evidence/packed-fixed-view-20261212
bash "$d/replay.sh"
```

For new runs use a checkout with both pinned commits available. The
consumer uses protoc 35.1 and builds a separate `protoc-gen-pbrs` for
each revision. Both sets of bindings passed on the new runtime for
all six types with run lengths 1, 0, 4 and 2, exact combined bytes
and sizes, and rejection of a malformed final segment.

```sh
work=$(mktemp -d)
bash "$d/replay.sh" --consumer "$work/consumer"
# Choose two available CPUs. This run used 4 and 2 on the same host.
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" --measure "$work/run"
```

- [Build inputs](build.sh) use pinned generated TestAllTypesProto3 peers,
  the locked comparison dependencies, thin LTO and one codegen unit.
  Tests ran on shared Linux x86-64, AMD EPYC 9V74, glibc 2.41 with
  Rust 1.100.0, Valgrind 3.24, binutils and GNU coreutils.
- The [merge](../packed-wire-merge-20261212/report.py) and
  [repeat-send](cycles.py) runs verify the full encoded result before
  timing. Case order is shuffled. The four labels rotate forward and in
  reverse. Both Prost and the repeated baseline use the base binary.
  Allocation counters run separately. Instruction estimates subtract
  eight iterations from 16 and divide by eight.
- Each raw timing row stores CPU and elapsed nanoseconds for the batch,
  then minor and major faults for the whole process. All peers use
  the same allocator settings within each comparison. The second
  setting changes glibc mmap and trim thresholds to 16 and 32 MiB.

## Next experiment

Start with `int64 parse 16 8`. Sixteen small integers in eight packed
runs took 13 allocation requests against Prost’s three and measured
0.47× Prost on both clocks. Inspect temporary storage in generated
[packed varint merges](../packed-segments-20261212/README.md).
Measure parsing, reading all values, sizing and writing separately.
Keep validation, negative values, non-minimal inputs and frozen bindings
in the comparison. Recheck fixed-width controls. Independently repeat
5 MB owned sends and edits with page faults, then measure uneven runs,
64-bit fields and per-message tails on qualified hosts.
