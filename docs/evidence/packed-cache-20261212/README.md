# What does a packed fixed32 update cost?

**PK-14g · dev-loop · December 12, 2026.** The existing writer wins most
on unchanged messages. For a producer replacing values on every send,
measure the update and the first write together. [Reuse a decoded batch](../../benchmarks.md#protobuf-and-code-generation)
if it fits in the existing storage. The [cache experiment](cache.patch)
slowed even the unchanged writes and stays out of the library.

## Generated bindings against Prost

The [consumer](cycle.rs) uses `TestAllTypesProto3` from
[`fef4e3a`](https://github.com/mingley/pure-protobuf/commit/fef4e3a1d143b6be68c2ff69c7a0b85d296fc3cb)
and Prost 0.14.4. Both start empty, collect the same `0..n` range, encode
twice, change the last word to `u32::MAX` and encode again. Each write
must match independently constructed wire bytes. Reused outputs start
empty with enough capacity. Owned outputs return a new vector.

Each cell gives **Prost time divided by pbrs time** for CPU / elapsed,
using the median of 12 paired process ratios from [the samples](cycles.json).
Larger ratios favor pbrs. The last column counts unchanged repeats that
met 3× for both clocks in the same round.

| Words | Output | Set + first write | Unchanged repeat | Edit + next write | Repeat at 3× |
| ---: | --- | ---: | ---: | ---: | ---: |
| 16 | Reused | 1.20 / 1.21 | 3.60 / 3.81 | 1.41 / 1.44 | 9/12 |
| 16 | Owned | 1.13 / 1.13 | 3.24 / 3.41 | 1.45 / 1.48 | 11/12 |
| 256 | Reused | 1.74 / 1.77 | 6.06 / 6.41 | 2.28 / 2.34 | 12/12 |
| 256 | Owned | 1.69 / 1.72 | 5.07 / 5.28 | 2.02 / 2.05 | 12/12 |

The setter alone lost to Prost in every round of all four cases. For
16 values with reused output it took 37.27 ns CPU versus 14.92 ns.
The timing binary made two setter allocations versus one for Prost.
[Enabling allocation counters changes this result](#check-the-timing-binary).
Editing discards the
cached bytes in pbrs. The next write rebuilt them with one allocation
of 64 or 1,024 bytes. Prost made none in those writes. Both reused
outputs without allocating on unchanged repeats. Owned outputs added
one allocation per write in both libraries.

These are batch averages, with 64 independent messages per batch and
2,400 batches per process after one warm-up. The [driver](cycles.py)
rotates execution order and shuffles the cases. Prost runs in the
baseline executable. Combined columns sum paired stage durations before
taking ratios. Empty message creation,
output cleanup and byte checks fall outside the timers. The edit includes
dropping the previous encoding. Timings include loop and clock costs,
which matter for tiny edits. A separate build counts allocation requests
over eight batches. These measurements cover one generated schema and
one shared Linux x86-64 host. Per-request tails, memory peaks, direct C
kernels, reflection and gRPC need separate runs.

## Check the timing binary

The allocation counter reported three setter allocations. Tracing the
actual optimized executable with [Callgrind](allocations.py) found two.
For the 16-word reused case, `cycle::main` called `malloc` for the 64-byte
vector and the 104-byte packed field. There was no third call for the
temporary `Box<Vec<_>>` in [`Repeated::from_vec`](../../../src/repeated.rs).
Check this on each compiler and profile before trying to optimize it.

The [trace counts](allocations.json) subtract eight batches from sixteen
to cancel setup and warm-up. Remove the eight allocations for the
outer message vectors, then divide by 512 messages. The full cycle
includes one setter, three writes and an edit.

| Output, either size | pbrs counter | pbrs timing binary | Prost, both builds |
| --- | ---: | ---: | ---: |
| Reused | 5 | 4 | 1 |
| Owned | 8 | 7 | 4 |

In the reused case all 1,024 other pbrs allocations for those 512
messages passed through `packed_bytes`. The trial gave the same counts.
The [stage data](cycles.json) reports the counting build. Use the
timing-binary trace for total allocation calls on this host.

## Why keep the existing cache lookup?

The [trial](cache.patch) checks for cached bytes before consulting
decoded values on a fixed-width field without a wire payload. In the
[20 controls](controls.json), 12 exceeded the 1% instruction regression
limit. For built fields written again into a reused vector, 16 values
went from 617 to 632 whole-iteration instructions. At 256 values the
count rose from 871 to 886. Compare the [baseline](base.svg) and
[trial](trial.svg) Callgrind profiles of 4,096 repeats at 256 words.

All 28 [generated writes](paired.json) exceeded that instruction limit.
Even an empty message with reused output went from zero to three
out-of-line fixed-width helper calls. Clearing a sibling field increased
the count from zero to twelve. This suggests a change in inlining.
The [16-round check](long.json) found over 2% higher median paired CPU
time in 26/28 cases. Across [large writes](large.csv.gz) allocation
counts and requested bytes matched the baseline. CPU time rose over 2%
in 8/40 default allocator cases and 4/20 [heap controls](../packed-fixed-20261212/README.md#why-check-the-allocator).

## Next experiment

Measure equal-length batch replacement followed by a write. Compare
the generated setter with [clear and refill](../../benchmarks.md#protobuf-and-code-generation)
and the equivalent Prost operations. Isolate the cost of rebuilding the
encoded payload after an edit. Include shrink, clear and refill cases,
measure retained capacity and verify unchanged repeats and unread
forwarding. Keep owned inputs, ranges and slices separate.

## Replay

From the repository root, the first two commands below the directory
assignment read the saved results with Python. The last runs a Rust test.

```sh
d=docs/evidence/packed-cache-20261212
python3 -B "$d/cycles.py" "$d/cycles.json"
bash "$d/replay.sh"
cargo test --locked -p pbrs --test repeated_storage packed_fixed32_refill
```

For fresh measurements, use the [Linux tools](../packed-empty-20261212/README.md#replay)
and [pinned Google build](../../../scripts/conformance.sh), then run
`bash "$d/replay.sh" "$(mktemp -d)/writes"`. The script exports the
revision above and applies the patch only inside the new directory.
The original run used Rust 1.100.0, thin LTO, one codegen unit, Python
3.12.14, Valgrind 3.24.0, glibc 2.41 and an AMD EPYC 9V74. Pre-change
records cover the [stage timings](initial-cycles.json), [28 writes](baseline.json)
and [20 controls](initial.json).

The [refill regression](https://github.com/mingley/pure-protobuf/commit/a3c20d15bbda0ac8d3a91c7856a18a0a260efaba)
passed on Rust 1.85 and 1.100. The unchanged shipping runtime passed
the Google v35.1 runner through Edition 2023 twice for required cases
and once with recommended cases enforced. The isolated patch only
ran the consumer checks.
