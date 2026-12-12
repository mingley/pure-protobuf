# Parsing a packed field sent in several runs

**PK-14m · December 12, 2026 · local dev-loop.**
[The generated parser](https://github.com/mingley/pure-protobuf/commit/3c7915ac95ac30b167ae092c8f13aa2c950aa207)
takes five allocation requests to parse 256 fixed32 values in eight runs,
down from 20 on [the previous build](https://github.com/mingley/pure-protobuf/commit/7117f5c86dfa0fc98adcaa1cc1e4658fc950648c).
Including size and write, the count fell from 21 to six. **Two large runs
still need work.** Writing 5 MB after parsing two runs took more CPU
than both the previous build and Prost.

[How to use the change](../../benchmarks.md#parse-a-field-sent-in-several-runs) ·
[Compare with Prost](#generated-bindings) · [Replay](#replay) ·
[Next experiment](#next-experiment)

## Why the run count matters

The first occurrence of a packed fixed-width field can stay in wire
form. Forwarding that field may never need a vector of decoded values.
When a second run arrives, the parser knows the byte counts and the
element width. The hypothesis was that it could reserve space for both
runs together, avoid copying each later payload into a separate `Wire`
and reuse the field allocation.

The [generator](../../../src/codegen/parse.rs) emits one call to
`append_fixed_run`. Only the six [built-in fixed-width codecs](../../../src/packed.rs)
provide it. A custom codec’s `MEMCPY_SAFE` flag alone gives no width or
layout guarantee. The helper validates before mutation and uses the
existing decoders, including the big-endian path. A getter may have
decoded the first run already. In that case the next run extends the
existing values and invalidates the cached bytes.

Use a [matching generator and runtime](../../codegen-compatibility.md#troubleshoot-a-missing-runtime-helper).
Frozen bindings keep using `append_wire`. The public slice and wire
append methods and generated varint path are unchanged.

## Generated bindings

The [consumer](merge.rs) uses `TestAllTypesProto3` and [Prost 0.14.4](../../../bench/src/peer_gen/prost14_tat.rs).
It concatenates ordinary Prost encodings of equal-length groups of ascending
values. Both peers parse the same input slice into an owned message.
Each preflight checks the size and bytes of the combined output.
The fixed32 test also checks an independently constructed encoding.

- **Parse** includes drop. One-run pbrs parsing can defer materialization.
  Use the edit row when the application needs decoded values.
- **Size** parses and queries the encoded length. **Write** parses, queries
  length and encodes into a preallocated output buffer reused across calls.
- **Edit** also replaces the last word before sizing and writing.
  The replacement is `u32::MAX` for fixed32 and `-1` for int64.

### 256 fixed32 values

Eight paired batches per case on the default allocator. Ratios are medians
of paired times, with the new pbrs time in the denominator. A number below
one means that the new parser took longer. The two ratios in each column
are process CPU and elapsed time.

| Operation | Runs | Requests before → after | Simulated instructions | Before / after | Prost / after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parse | 1 | 2 → 2 | −0.80% | 1.06 / 1.06 | 3.68 / 3.69 |
| Parse | 2 | 6 → 3 | −37.82% | 1.54 / 1.58 | 3.21 / 3.22 |
| Parse | 8 | 20 → 5 | −51.34% | 2.25 / 2.25 | 2.33 / 2.37 |
| Write | 1 | 2 → 2 | −0.66% | 1.03 / 1.03 | 4.59 / 4.60 |
| Write | 2 | 7 → 4 | −26.82% | 1.34 / 1.34 | 3.58 / 3.59 |
| Write | 8 | 21 → 6 | −42.42% | 1.82 / 1.82 | 2.73 / 2.73 |
| Edit | 8 | 21 → 6 | −42.35% | 1.88 / 1.85 | 2.81 / 2.82 |

On the eight-run write, median CPU was 707 ns before, 387 ns after and
1,063 ns for Prost. Requested bytes fell from 4,928 to 3,064 and peak
live bytes stayed at 2,152. The [before](base.svg) and [after](trial.svg)
Callgrind profiles include preflight and 16 iterations. Generated
`merge_bytes` fell from 114,278 to 47,455 inclusive instructions
(58% to 36% of the visible `merge::main` stack). `compute_size` stayed
at 12,152. Separate [longer runs on CPU 4](followup.json) and
[CPU 2](repeat.json) each won 16/16 CPU pairs against the previous
build. The median ratios against Prost were 2.85× on both cores.

### What still loses

In the [default sample](samples.json), 26 of 60 cases had both medians
at least 3× Prost. Thirteen fell below parity on at least one clock.
The median for two runs of the same baseline binary differed from one by
more than 2% on at least one clock in 17 cases. These counts cover this
experiment only. Individual request tails, full materialization on read,
throughput under contention and gRPC transport remain separate questions.

For **5 MB** (1,250,000 fixed32 values), two-run parse alone used three
requests and measured 3.27× Prost on CPU. Adding a size query reduced
that ratio to 0.68×. Writing reached 0.90×. The longer write tests on
CPUs 4 and 2 measured 0.94× and 0.91× the previous build, and 0.91× and
0.90× Prost. Even one-run write measured 0.96× the previous build in
the short sample. Eight-run write improved to 1.18× the previous build
and still measured only 0.92× Prost.

The two-run write requested 12,500,120 bytes, down from 17,500,240.
Both builds peaked at 10,000,104 live bytes beyond setup. The size
query alone adds a 5 MB encoded cache to the decoded field. Repeating
the 24 larger cases with [different glibc thresholds](heap.json) put
all their median ratios above 3× Prost on both clocks, but 13 controls
differed by over 2% and the two-run write still lost to the old build.
Keep the default results. The alternate setting tests sensitivity.

## Controls and rollback

The [before](base.json) and [after](trial.json) profiles cover 36 small
cases and 24 larger cases. All 28 split fixed32 cases reduced requests.
No request count or peak rose. All 36 small cases passed the
[local instruction guard](../../scoreboard.md#win-rules), with a maximum
increase of 0.18% on int64. Revert or rework if a repeated primary
instruction or allocation regression exceeds 1%, if split cases lose the
2% resource improvement, or if a wire, cache or compatibility test fails.
The larger cases lack instruction profiles.

Two earlier ideas did worse.

- [Changing the generic wire merge](reuse.patch) saved seven requests
  for eight runs but slowed an independent negative int64 parse to 0.887×
  and [0.889× on repeat](held/long.csv.gz). This patch stays out.
- [Choosing an append method in each generated arm](branch/generator.patch)
  removed the extra copies. Its 16-word single-run write measured 0.95×
  and [0.93× on repeat](branch/repeat.json) the previous build. The new
  helper measured 1.02× in both longer checks.

The independent [ID consumer](controls.sh) has different [executable
section hashes](text.sha256) across builds. All 23 cases matched exactly
on [instruction, request and byte counts](paired.csv.gz). The negative
int64 parse measured 0.998× and [0.997× on repeat](long.csv.gz).
A cached large integer read measured 1.001× and 0.984×. Keep these
controls when changing the shared runtime.

## Compatibility checks

[The public regression](../../../tests/repeated_storage.rs) measured 20
requests before the change. It now checks a ceiling of five, all 256 values
in order, the exact combined encoding and an invalid later run.
[The runtime test](../../../src/packed/wire_tests.rs) covers both sides
of a read and keeps NaN payload bits and negative zero intact.

On clean `3c7915a`, the [pinned Google v35.1 conformance report](conformance.json)
records 5,631 binary/JSON and 909 text successes on each of the two
required runs and the recommended run. This runner covers through Edition
2023. The shared-consumer command passed 254 tests. All 13 bundled
bindings matched regeneration. Rust 1.100 passed 333 tests across the
library, live and frozen compatibility, Google fixtures, runtime and
repeated storage. Rust 1.85 passed 283 library, runtime and repeated
storage tests. The no-default-features storage tests and the alloc-only
`thumbv7em-none-eabi` check also passed. No big-endian host was tested.

```sh
cargo test --locked -p pbrs --lib --test codegen_compat --test google_shared --test runtime --test repeated_storage
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
./scripts/conformance.sh
./scripts/regen-generated.sh --check
./scripts/test-rust-out-shared.sh
```

## Replay

From the repo root, read the saved results with Python 3.11+ and run the
generated regression with the normal default features.

```sh
d=docs/evidence/packed-wire-merge-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --lib --test repeated_storage fixed_run
```

[Check a fresh application](consumer.sh) with both commits available
and protoc 35.1. The script builds the two plugins in independent target
directories and compiles both sets of bindings against the new runtime.
It checks unequal runs, a zero-length run, combined bytes and malformed
trailing input for all six fixed-width types.

```sh
work=$(mktemp -d)
bash "$d/consumer.sh" "$work/compat"
```

For a fresh local benchmark with both commits available, choose two CPUs
allowed by your host. This is an opt-in comparison outside CI.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" "$work/results"
```

- The run used Linux x86-64 on a shared AMD EPYC 9V74, glibc 2.41,
  Rust 1.100.0, thin LTO and one codegen unit. Use protoc 35.1, binutils,
  patch, GNU coreutils and Valgrind 3.24. The replay checks the eight-run
  fixture and the combined encoding with protoc. [Build inputs](build.sh)
  use the locked comparison crate and the checked-in generated peers.
- [Operation profiles](operations.py) count requests including reallocations,
  total requested bytes and peak live bytes above the starting point in a
  separate binary. Callgrind instructions per small operation use the
  difference between 16 and eight iterations divided by eight.
- [Timing rows](report.py) store process CPU and elapsed nanoseconds per
  batch, then minor and major faults for the whole child. No allocation
  counting runs during timing. Case order is shuffled and peer order rotates
  in both directions. Prost and the repeated control use the base binary.
  The alternate glibc mapping and trimming thresholds are 16 and 32 MiB.
  All variants use identical settings within a comparison.

## Next experiment

Separate the [cost of sizing](../packed-size-20261212/README.md) from
writing. Start with 5 MB in **two** runs. Try using the checked byte
length of decoded built-in values and writing directly into the caller’s
buffer. Preserve unread forwarding and the byte order conversion on
big-endian systems. Recheck one, two and eight writes, both allocator
settings, peak live bytes and faults. Include uneven splits, 64-bit
elements and the 16-word single-run control. Require independent tails
and qualified hosts before making a production performance claim.
