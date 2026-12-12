# Merging repeated packed fields

**PK-04g · December 12, 2026 · local dev-loop.** A protobuf sender can
split one repeated field across several packed runs. If you implement
a custom `PackedCodec`, the [fix](https://github.com/mingley/pure-protobuf/commit/075c1927fcbedf5e0b5365cd1dbf5f94a8781218)
makes a failed decode of a previous lazy run visible to the appending
caller. The field cannot expose a partial list from that failed merge.

**Generated varint parsers still use the original allocation strategy.**
Two experiments
saved seven allocation calls when reading 16 IDs split into eight runs.
Both missed the [1% single-segment guard](../../plan/world-class/README.md#scoreboard)
in a second consumer. Neither patch is in the runtime.
For generated fixed-width fields, see the [separate merge measurements](../packed-wire-merge-20261212/README.md).

- [Error and recovery behavior](#a-merge-could-hide-a-decode-error) for custom codecs
- [Generated operations and results](#which-operation-matches-your-application) against Prost
- [What to try next](#what-to-try-next) and [replay commands](#replay-the-measurements)

## A merge could hide a decode error

A custom [PackedCodec](../../../src/packed.rs) can validate a payload
successfully, then write part of a value list and return a decode error.
A single packed run can stay in wire form until the next run arrives.
On that second append, the previous code ignored errors from decoding
the first run, decoded the second and could return success with a
partial list. The new [regression](../../../src/packed/wire_tests.rs)
failed on `992aefa` and passes on the fixed revision. Run it with

```sh
cargo test --locked -p pbrs --lib append_propagates_a_decode_error_in_the_first_lazy_segment
```

A validation failure leaves the previous field intact. After validation,
the merge clears cached bytes, moves the previous values or wire into
local storage and publishes the combined values only after both runs
succeed. A decode error returns `Err`. A panic still unwinds. In either
case the field is empty and a subsequent valid append works. Callers
that need to preserve the original field on a custom decode failure
can merge into a clone.

The tests exercise an unread first run, a cached first run and the
fixed-width byte path. This fix is specific to appending fields.
Infallible getters and encoding accessors have separate contracts.
We did not observe a built-in protobuf codec accepting a malformed
segment in this experiment.

## Why reuse the box?

The [previous experiment](../packed-reserve-20261211/README.md) focused
on the vector inside a single packed field. With multiple runs, a second
allocation matters. The generated parser saved the first run as wire
bytes, then allocated a new box for the field after each additional run.
Even when it could reuse the vector, it replaced the box.

For 16 IDs split into eight equal runs, the [baseline profile](profiles/base.svg)
measured 6,163 simulated instructions per read. The old path requested
1,152 bytes in 12 allocation calls. Seven replacements accounted for
728 of those bytes on this target. Each trial below keeps the first
append lazy and reuses the existing box after a successful merge.
The [earlier combined trial](../packed-construction-20261211/README.md)
also changed setter and mutation code. Those changes stay out of this
experiment.

The [first version](reuse.patch) reduced the read to five calls, 424
bytes and [4,480 instructions](profiles/reuse.svg). It won all 32 CPU
pairs on that input at 1.65–1.66× against the base. The 256 nine-byte
control lost ground on both runs, at 0.981× and 0.989×. The cached
getter also slowed to 0.836× and 0.812× despite keeping the same 484
simulated instructions. We held that version.

The [second version](separate.patch) keeps the merge in a separate
function. In the controls binary, `nm -SC` reports 3,413 bytes for
the generated `Ids::merge_bytes` symbol at baseline and 3,549 for
the first version. The separate version uses 2,324 bytes for that
symbol plus 774 for the merge helper. These are symbol sizes in this
particular binary. They do not establish what caused a timing change.

## Which operation matches your application?

Every row uses the same [generated field](../../../proto/codec_cases.proto),
a packed list of `int64` IDs. The [consumer](segments.rs) uses identical
values in each layout. The seed is 42. One in four IDs is negative
and the others are small nonnegative values.

| Label | Input or operation |
| --- | --- |
| single | One packed run. This is the control. |
| split | Two equal packed runs. |
| eight | Eight equal packed runs. |
| mixed | Two packed runs with one unpacked ID between them. |
| parse | Parse a fresh owned message and drop it. |
| read | Parse and sum every ID using the generated getter. |
| append | Parse and sum every ID, then push 99 and −7. |

The number in the case name is the total ID count. Each executable
checks every value, canonical serialization and the bytes after each
push against Prost 0.14.4 before timing. It also checks that both
libraries reject a varint that ends in a later segment. A single
packed run lets pbrs defer decoding. Reading all values exercises that
work even on a single run.

Times are median process CPU nanoseconds per operation in the initial
capture. Ratios are medians of paired times, first for the initial
capture, then for a longer repeat. Base/new compares the two pbrs builds.
Wins count pairs against the base. Prost/new divides the lower of both
Prost times in the same block by the candidate pbrs time. Higher is
better for pbrs. Allocation calls and requested bytes show base/new.
Ir saved is the reduction in simulated instructions.

| Case | Base ns | Trial ns | Base/new | Longer | Wins | Prost/new | Longer | Calls | Bytes | Ir saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parsesingle16` | 69.8 | 71.3 | 0.999× | 0.994× | 14/32 | 1.43× | 1.42× | 2/2 | 184/184 | -0.27% |
| `parsesplit16` | 214.1 | 190.8 | 1.139× | 1.129× | 31/32 | 0.55× | 0.56× | 6/5 | 512/408 | 7.06% |
| `parseeight16` | 414.2 | 255.4 | 1.634× | 1.658× | 32/32 | 0.51× | 0.51× | 12/5 | 1152/424 | 26.73% |
| `parsemixed16` | 246.4 | 228.6 | 1.071× | 1.076× | 30/32 | 0.46× | 0.46× | 7/6 | 768/664 | 6.43% |
| `parsesingle256` | 371.5 | 367.6 | 1.010× | 1.028× | 26/32 | 2.49× | 2.53× | 2/2 | 1064/1064 | -0.09% |
| `parsesplit256` | 1,138.8 | 1,095.8 | 1.041× | 1.039× | 30/32 | 0.83× | 0.83× | 6/5 | 4760/4656 | 1.26% |
| `parseeight256` | 1,489.2 | 1,300.3 | 1.138× | 1.129× | 30/32 | 0.72× | 0.73× | 16/9 | 5872/5144 | 7.21% |
| `parsemixed256` | 1,185.4 | 1,143.3 | 1.039× | 1.052× | 31/32 | 0.80× | 0.81× | 7/6 | 8856/8752 | 1.27% |
| `readsingle16` | 172.2 | 163.9 | 1.018× | 1.003× | 20/32 | 0.62× | 0.62× | 5/5 | 408/408 | -0.07% |
| `readsplit16` | 203.2 | 182.1 | 1.117× | 1.127× | 32/32 | 0.58× | 0.59× | 6/5 | 512/408 | 6.92% |
| `readeight16` | 409.3 | 249.8 | 1.633× | 1.638× | 32/32 | 0.52× | 0.52× | 12/5 | 1152/424 | 26.45% |
| `readmixed16` | 234.8 | 220.3 | 1.067× | 1.067× | 31/32 | 0.49× | 0.49× | 7/6 | 768/664 | 6.32% |
| `readsingle256` | 1,084.5 | 1,071.0 | 1.009× | 1.010× | 26/32 | 0.87× | 0.86× | 4/4 | 4136/4136 | -0.02% |
| `readsplit256` | 1,147.2 | 1,123.7 | 1.021× | 1.024× | 29/32 | 0.82× | 0.83× | 6/5 | 4760/4656 | 1.23% |
| `readeight256` | 1,476.4 | 1,311.5 | 1.128× | 1.119× | 32/32 | 0.72× | 0.72× | 16/9 | 5872/5144 | 7.06% |
| `readmixed256` | 1,184.2 | 1,161.7 | 1.020× | 1.021× | 26/32 | 0.80× | 0.80× | 7/6 | 8856/8752 | 1.24% |
| `appendsingle16` | 203.1 | 198.4 | 1.018× | 1.009× | 22/32 | 0.62× | 0.62× | 6/6 | 664/664 | -0.06% |
| `appendsplit16` | 238.6 | 209.4 | 1.150× | 1.145× | 32/32 | 0.62× | 0.63× | 7/6 | 768/664 | 6.24% |
| `appendeight16` | 437.7 | 269.7 | 1.612× | 1.621× | 32/32 | 0.57× | 0.58× | 13/6 | 1408/680 | 25.00% |
| `appendmixed16` | 260.2 | 237.8 | 1.087× | 1.096× | 30/32 | 0.54× | 0.55× | 7/6 | 768/664 | 6.08% |
| `appendsingle256` | 1,134.9 | 1,111.7 | 1.031× | 1.021× | 29/32 | 0.85× | 0.85× | 5/5 | 8232/8232 | -0.02% |
| `appendsplit256` | 1,176.6 | 1,145.8 | 1.033× | 1.039× | 29/32 | 0.84× | 0.84× | 7/6 | 8856/8752 | 1.20% |
| `appendeight256` | 1,523.4 | 1,338.0 | 1.141× | 1.127× | 30/32 | 0.74× | 0.73× | 17/10 | 9968/9240 | 6.95% |
| `appendmixed256` | 1,222.8 | 1,157.7 | 1.040× | 1.046× | 28/32 | 0.81× | 0.81× | 7/6 | 8856/8752 | 1.23% |

The table shows the **second experiment** against `992aefa`. It won
547 of 576 pairs on split and interleaved inputs, including all 32 full
reads of 16 IDs in eight runs. That case took
[4,533 simulated instructions](profiles/separate.svg).
Even there the ratio against Prost was 0.52×. Prost requested 224 bytes
in three calls. No split operation had a median ratio above 1× against
the faster linked Prost.

## Single-segment checks

The [23 earlier controls](../packed-pairs-20261211/README.md)
use a separate executable. We kept the single-run layout in the new
consumer too. For the second experiment, neither the first nor the
longer capture showed a median loss over 1% on the six single-run
cases in the new binary. In the earlier binary, parsing and dropping
256 ascending IDs gave base/trial ratios of 0.958× and 0.962×.
Reading 16 negative IDs gave 0.976× and 0.981×. Reading 256 one-byte
IDs gave 0.981× and 0.989×. The already cached getter fell to 0.853×
and 0.816×. It never merges a second run. These results are sensitive
to the consumer build and do not isolate a cause.

## What to try next

Rebase the merge experiments onto the error fix. Measure any extra
allocation from an interleaved unpacked value. At 256 IDs, a full read
on the baseline requested 4,760 bytes for a split and 8,856 when the
middle value was unpacked. Compare ownership and growth at the first
push. Keep the same canonical values and the error and panic tests.

Use both executable layouts before changing how the field is stored.
To isolate the cached-read variation, compare repeated independent
links of the unchanged base and trial with identical optimization flags.
Keep the existing 1% limit and report all runs, including losses.

## Replay the measurements

From the repository root, run these commands with Python 3.10 or later.
Set `trial` to `reuse` for the first experiment. Both measurement sets
cover proposals we held back. The correctness fix has a separate
verification command below.

```sh
proof=docs/evidence/packed-segments-20261212
controls=docs/evidence/packed-wide-reads-20261211/measure_reads.py
trial=separate
run=$proof/samples/$trial
python3 -B "$proof/segments.py" "$run-segments.csv.gz"
python3 -B "$proof/segments.py" "$run-extended.csv.gz" --long
python3 -B "$controls" "$run-main.csv.gz"
python3 -B "$controls" "$run-long.csv.gz" --long
```

To rebuild, use a fresh directory on Linux with Rust 1.100.0, protoc
35.1, GNU patch and Valgrind 3.24.0 with Callgrind. Set
`CARGO_NET_OFFLINE=true` if dependencies are cached.

```sh
# Check the committed fix against Prost, without a performance run.
bash docs/evidence/packed-segments-20261212/replay.sh verify /tmp/pbrs-verify

# Rebuild and measure a proposed optimization.
bash docs/evidence/packed-segments-20261212/replay.sh separate /tmp/pbrs-segments
```

In `verify` mode the [script](replay.sh) extracts the fix at
`075c1927fcbedf5e0b5365cd1dbf5f94a8781218` and runs the generated
consumer on all 24 cases for each library. The performance modes extract
`992aefab43b26d543a35ac3d94a094ccf5cfa78e` and apply one runtime patch.
The script checks the source hashes of the two generated consumers and builds
the [locked proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
with thin LTO and one codegen unit. The first and second captures use
16 blocks each. The second uses four times as many iterations per block.

The [measurement harness](../packed-construction-20261211/measure.py)
uses 2,048 warmups per sample with deterministic shuffles and alternating
peer and build order. A separate build counts allocations and
reallocations. Requested bytes count the full request even when
an allocation can grow in place. Callgrind simulated instruction counts
subtract the 500-operation window from the 1,000-operation window
and divide by 500. The profile diagrams show the longer window.
Use the paired CSV timings for comparisons. The [capture metadata](samples/runs.json)
includes binary hashes and cgroup counters.

This was one x86-64 Linux 6.18.64 host with an AMD EPYC 9V74 on logical
CPU 4. No capture recorded cgroup throttling. The results cover the
native generated bindings for one field shape. Direct C kernel speed,
RPC throughput and tails, and Arm execution remain unmeasured here.

## Compatibility checks

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
```

The committed fix passed 278 focused tests on stable, 239 MSRV tests
and 17,843,009 differential inputs. The [generated tests](../../../tests/runtime.rs)
check split and unpacked values, mutation, order and round trips. The original
generated consumer passed 248 tests across 19 upstream suites and one
local suite. Five file exclusions and two scoped exclusions
remain. The embedded target was compile-only. No new unsafe code was
added. Miri, Arm execution and release qualification were outside this run.

The [conformance report](conformance.json) uses the native debug
binary at `075c192` and a cached Google v35.1 runner with SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`.
Both required runs and the recommended run each passed 5,631 binary/JSON
and 909 text cases through Edition 2023 with zero skips. The
[release conformance script](../../../scripts/conformance.sh) builds
a fresh runner.
