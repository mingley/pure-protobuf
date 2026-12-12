# Packed integers in one or more runs

**PK-04k / PK-04l · December 12, 2026 · local dev-loop · both changes held.**
The best candidate parsed 16 mixed IDs in eight runs about 1.71× as fast
as the previous pbrs build. **It also slowed a single run of 256 IDs
by about 3% on two CPUs.** That exceeds the [1% limit](../../plan/world-class/README.md#scoreboard).
The production parser stays at [the baseline](https://github.com/mingley/pure-protobuf/commit/1359426c4b0a4ce4a1493ae442e2df7b2bf052d9).
The [regression tests](https://github.com/mingley/pure-protobuf/commit/1e9ace7eb5f2f527f551f69dd6262b2f0358caec)
exercise the unchanged implementation.

[Read packed IDs in Rust](../../benchmarks.md#read-packed-integers-from-a-complete-message) ·
[Compare with Prost](#generated-ids) · [Replay](#replay) ·
[Next experiment](#next-experiment)

## What you can use today

If you already have a shared `Bytes` buffer, `parse_bytes` can retain a
window into it. The [storage test](../../../tests/repeated_storage.rs)
parses 16 small int64 values in one run of `TestAllTypesProto3`. On
this host `parse(&input)` made **three** allocation requests and
`parse_bytes(shared)` made **two**. The test prepares and clones the
buffer before measuring, drops the original handle, then verifies the
values and serialized bytes. Buffer creation, cloning and the first
read are outside the counts. Do not copy a slice into `Bytes` just to
save this allocation.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_varint_parse -- --nocapture
```

## Nested messages

The [runtime tests](../../../tests/runtime.rs) exercise borrowed and
shared input. One fixture places a bytes field between packed runs and
ends with a non-minimal integer. Another has two packed runs inside a
child followed by a field on the parent. Both pbrs entry points and
Google protoc 35.1 read child values 1 and 2 and parent value 7. All
reject a truncated final child varint, even though the next parent tag
could terminate it.

An untouched lazy child can retain its two original runs. The Rust test
takes a mutable reference to force re-encoding and checks the resulting
single run against the same expected bytes as [protoc](google.sh).
Wire equality before editing is unnecessary for semantic equivalence.

```sh
cargo test --locked -p pbrs --test runtime packed_varint
bash docs/evidence/packed-varint-merge-20261212/google.sh
cargo test --locked -p pbrs --lib fixed_byte_append_does_not_publish_a_failed_decode
```

The [custom-codec test](../../../src/packed/wire_tests.rs) also covers
a lazy first run that decodes successfully before a second run writes
partial values and fails or panics. The field becomes empty and accepts
a fresh run.

## What we tried

1. [PK-04k](generic.patch) shared the validated merge code between
   `append_wire` and `append_bytes`. It saved seven allocation calls
   for eight runs. In a separate consumer, parsing 256 ascending IDs
   took 0.950× and 0.958× the previous speed. Parsing 256 mixed IDs
   in one run took 0.962× in both captures. See the
   [controls](generic/controls/paired.csv.gz) and [longer repeat](generic/controls/long.csv.gz).
2. [PK-04l](helper.patch) moved the decision into a generated runtime
   helper. It borrowed later runs directly, kept shared first runs
   lazy and avoided retaining a whole parent for a final borrowed
   payload. It retained the original offset guard. All 23 independent
   controls stayed within the limit or improved in both captures. The
   **single mixed run** below still lost in the other consumer.
3. Three shorter checks tested [inline branches](inline.patch),
   [copying before validation](copyfirst.patch) and
   [keeping the helper out of line](outlined.patch). Single-run
   `parsesingle256` CPU ratios were [0.986×](inline.json),
   [0.978×](copyfirst.json) and [0.985×](outlined.json).
   These were ten-pair exploratory checks against pbrs alone.
   The copy-first check overlapped local builds. None qualified.

## Generated IDs

Both builds use the same [schema](../../../proto/codec_cases.proto).
The [ID consumer](../packed-segments-20261212/segments.rs) checks
values, canonical bytes, mutation and rejection of a truncated segment
against Prost 0.14.4 before timing. One quarter of the IDs are negative.
`parse` parses and drops, `read` parses and sums every ID, and `append`
also pushes two values. `mixed` interleaves one unpacked ID. The
[independent controls](../packed-wide-reads-20261211/measure_reads.py)
use a different executable and include a cached getter.

Ratios are medians of paired **previous time / helper time**. Higher is
better. Each capture uses 16 blocks. CPU 2 runs four times as many
iterations per block as CPU 4.

| Case | CPU before → helper on CPU 4, ns | CPU ratio on 4 / 2 | Requests before → helper | Simulated instructions before → helper |
|---|---:|---:|---:|---:|
| 16 IDs, parse eight runs | 415 → 243 | 1.710× / 1.713× | 12 → 5 | 6,146 → 4,054 |
| 16 IDs, read eight runs | 401 → 240 | 1.670× / 1.709× | 12 → 5 | 6,210 → 4,118 |
| 16 IDs, parse mixed | 245 → 213 | 1.153× / 1.162× | 7 → 6 | 3,604 → 3,319 |
| 256 IDs, parse eight runs | 1,474 → 1,274 | 1.154× / 1.131× | 16 → 9 | 22,643 → 20,551 |
| 256 IDs, parse one run | 356 → 368 | **0.973× / 0.971×** | 2 → 2 | 3,404 → 3,334 |
| 256 IDs, read one run | 1,063 → 1,059 | 1.002× / 0.999× | 4 → 4 | 17,264 → 17,194 |

The helper lost 29 of 32 CPU pairs on the one-run parse. Elapsed ratios
also measured 0.973× and 0.971×. The two linked Prost builds measured
1.006× and 0.999× there. Elsewhere even unchanged code moved. The cached
getter kept 484 instructions while timing shifted by more than 50%.
Treat small timing differences cautiously.

Compared with the faster Prost in each block, the eight-run 16-ID parse
measured **0.554× and 0.549×**. Across the [24 cases](helper/segments/paired.csv.gz)
and [long repeat](helper/segments/long.csv.gz), none reached median
3× Prost on both clocks. Twenty-two fell below parity on either clock
in both captures. The [23 controls](helper/controls/paired.csv.gz)
and [repeat](helper/controls/long.csv.gz) had four at 3× and 15 below
parity in each capture. These are operation-specific batch measurements.
Individual tails, gRPC endpoints and qualified hosts remain unmeasured.

## Full generated message

The [TestAllTypesProto3 consumer](../packed-wire-merge-20261212/merge.rs)
parses **ascending** values from the same borrowed slice. A write also
sizes and encodes into reusable storage. An edit changes the last ID
to −1 before sizing and writing.

| 16 IDs in eight runs | Median CPU ns, baseline / helper / Prost | Median elapsed ns, baseline / helper / Prost | Requests, baseline / helper / Prost | Prost / helper CPU time |
|---|---:|---:|---:|---:|
| Parse | 633 / 471 / 287 | 632 / 471 / 287 | 13 / 6 / 3 | 0.602× |
| Write | 920 / 742 / 651 | 926 / 743 / 652 | 15 / 8 / 3 | 0.883× |
| Edit | 983 / 780 / 651 | 983 / 780 / 652 | 16 / 9 / 3 | 0.832× |

Parsing requested 1,704 / 976 / 224 bytes with peaks of 984 / 880 /
128 bytes above the starting point. Callgrind instructions fell from
7,984 to 5,923 per parse. The [baseline](helper/merge/base-int64.svg)
and [helper](helper/merge/trial-int64.svg) graphs include setup, checks
and 16 iterations. `append_wire` accounted for 70,542 of 173,150
inclusive instructions in `merge::main` (40.7%). `append_varint_run`
used 45,331 of 137,935 (32.9%) in the helper build.

[Before](helper/merge/base.json) and [after](helper/merge/trial.json)
show no allocation or peak increase across 60 cases. The largest small
instruction increase was 0.63%. In [eight timing pairs](helper/merge/samples.json)
35 cases reached 3× on both clocks, seven lost to Prost and 17 had
a same-binary control more than 2% away from 1. A two-run 5 MB fixed32
edit also slipped to 0.94× the baseline CPU speed in this short sample.
No causal attribution or production speed claim follows.

## Replay

Use Python 3.11+ and Bash. With no arguments this reads the archived
measurements without compiling or running benchmarks.

```sh
d=docs/evidence/packed-varint-merge-20261212
report=$(mktemp)
bash "$d/replay.sh" > "$report"
grep -E 'parsesingle256|parseeight16|int64 parse 16 8' "$report"
```

For a new run, use a full checkout containing `1359426`. Select
CPUs available to you and a fresh output directory. The script builds
the patched tree using a temporary Git index and object directory.
It leaves the checkout unchanged. Choose `helper` or `generic` for a
full pair, or `inline`, `copyfirst` or `outlined` for one short check.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" helper "$work/measurements"
```

- Linux x86-64, shared AMD EPYC 9V74, glibc 2.41, Rust 1.100.0,
  protoc 35.1, GNU patch, Valgrind 3.24 and binutils. The [build](build.sh)
  uses the locked proof crate, thin LTO and a single codegen unit.
- The ID harness alternates peers and revisions in shuffled blocks.
  Allocation counters run separately. Callgrind compares 500 and 1,000
  iterations. Full-message instruction counts use 8 and 16 iterations.
  That harness rotates four labels and stores batch CPU, elapsed and
  child minor and major faults. It reuses the PK-14n baseline executable
  built at `640fdd9`. Its compiler inputs match `1359426`.
- The helper tree `e31ecdc4712039a556870dc2f77bb2dc55738a74` includes
  the nested regression added after timing. Its runtime and generator
  are identical to those measured. It passed 349 stable tests, 288
  Rust 1.85 tests, no-default storage, alloc-only, Clippy, all 13
  regeneration checks and 248 shared tests plus six shim tests.
  [Google v35.1](helper-conformance.json) passed twice for required
  and once for recommended cases through Edition 2023. This evidence
  belongs to the experiment. It does not qualify a release.

## Next experiment

Isolate `parsesingle256` before changing another parser. Keep the same
256 mixed IDs, compare validation alone with copying and parsing, and
vary input alignment on both revisions. Measure other negative-value
distributions and independent linked binaries. Preserve all 23 controls,
the same count of complete varints and the 1% regression limit.
Only reconsider a merge if the split-run savings remain, the single-run
loss clears and compatibility checks still pass.
