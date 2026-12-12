# Packed integers that use ten bytes

**PK-04p · December 12, 2026 · local dev-loop comparison**

[Choose a field for signed deltas](../../benchmarks.md#choose-a-packed-integer-type-for-signed-deltas) ·
[Check compatibility](#compatibility) · [Replay the benchmarks](#replay)

**Decision.** Keep the production decoder. All four changes reduced
the cost of reading negative IDs. Each made other reads slower.
The [new regression test](#compatibility) checks that the last byte
controls exactly one bit of the decoded value.

## What we measured

The [wide-value experiment](../packed-wide-payload-20261212/README.md)
slowed three split-field cases. Tracing those workloads showed that
none called the wide helper. They contain short values and ten-byte
negative IDs. [Parsing 256 IDs in eight runs](eight-runs.svg) took 19,563 simulated
instructions, including 13,563 in `bulk_decode_varints`. In a list of
256 negative IDs, that function used 22,362 of the
[25,844 instructions](base.json). See the [negative ID profile](base.svg).

The decoder checks for nine continuation bits and a final byte of
`0` or `1`. Once that check succeeds, the first eight groups supply
56 payload bits. The ninth supplies seven more, and the final byte
supplies bit 63. Packing several groups at once could reduce the
work of reconstructing each ten-byte value.

The generated Rust `Ids` benchmark starts from identical borrowed
bytes, parses the message and sums all 256 `int64` values. On
each CPU we take the median of 16 paired time ratios.
We use the faster of the two linked Prost builds in each pair.
Ratios above 1 favor the experiment.

| Ten-byte path | CPU ns on CPU 4, base → trial | Simulated instructions | Gain over pbrs | Speed vs Prost | Cases ≥3× / below parity |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Pack nine groups inline](ten/change.patch) | 1,338 → 1,210 | [21,254](ten/profile.json) | 1.108–1.109× | 1.291–1.298× | 6 / 27 |
| [Also reuse the wide window](both/change.patch) | 1,352 → 1,186 | [21,258](both/profile.json) | 1.145–1.153× | 1.214–1.238× | 5 / 24 |
| [Pack eight groups and form the high byte separately](low/change.patch) | 1,344 → 1,202 | [21,512](low/profile.json) | 1.100–1.114× | 1.172–1.184× | 5 / 27 |
| [Call a separate function](outline/change.patch) | 1,363 → 1,226 | [23,298](outline/profile.json) | 1.096–1.110× | 1.276–1.277× | 5 / 27 |

For 256 negative IDs, the first column of numbers gives median
process CPU time per read. The ranges cover CPU and elapsed time
ratios across both captures.
The last column counts all 47 cases. A case reaches 3× when both
clocks clear it in each capture. A case falls below parity when at
least one clock loses in each capture. The [replay](#replay) lists
every result, including cases that changed sides.

The 256 negative IDs took 4 allocation calls and 5,752 requested
bytes in each pbrs build, compared with 7 calls and 4,064 bytes
for Prost. No patch changed pbrs allocation counts or bytes on
any of the 47 cases.

## Why the decoder stays unchanged

The [gate](../../plan/world-class/README.md#scoreboard) requires
at least 2% fewer instructions or allocations on a target case
and no primary regression above 1%. Every patch cleared the
first condition and failed the second.

- **Inline, high byte and separate function.** Reading 256 two-byte
  values took 4,794 simulated instructions before the change. The
  three patches took 5,146 (+7.34%), 5,150 (+7.43%) and 5,181
  (+8.07%) respectively. None of these IDs needs a tenth byte.
- **Combined with [wide window reuse](../packed-wide-payload-20261212/README.md).**
  The three previous [split-field losses](both/segments/) cleared
  the time limit in both captures. Five [other controls](both/controls/)
  lost on both CPUs. They cover one-byte, two-byte, sequential and
  mixed values, plus a sum of previously decoded IDs. That sum
  took 26.88 → 41.71 ns and 28.08 → 41.81 ns even though it still
  used 484 instructions. It never enters the decoder.

The linked Prost copies differed by about 10% on the negative IDs
in the combined build. Use the faster peer and retain the controls.
Code placement may contribute to timing differences. These runs
do not isolate its effect.

## Next experiment

Before changing the short-value loop again, profile a separate
loop for consecutive ten-byte values. Enter it only after the
existing check for a valid tenth byte. Compare the cost of entering
and leaving it on alternating short and negative IDs with the
savings on all-negative runs. Check instructions on two-byte IDs
first. Then retest the cached sum and split cases across independent
links. Keep the [same-executable comparison](../packed-wide-payload-20261212/README.md#why-the-patches-stay-out)
as a diagnostic.

## Compatibility

The [generated Rust test](../../../tests/runtime.rs) puts two values
with the same first nine groups in `packed_uint64`. They differ only
in bit 63. Six more values keep both reads inside the bulk loop.
For each affected value, the test also tries an overflowing tenth
byte, a tenth continuation and a missing final byte. Shortening the
field length as well as the payload isolates the incomplete value.

| Input | pbrs `parse` and `parse_bytes` | Prost 0.14.4 | C++ protoc 35.1 and Python upb 7.35.1 |
| --- | --- | --- | --- |
| Tenth byte `00` or `01` | Same eight values and shorter re-encoding | Same | Same |
| Tenth byte `02` | Reject | Reject | Accept and drop the excess bit |
| Tenth byte `80` or missing | Reject | Reject | Reject |

The overflow difference also appears in [signed fields](../packed-validate-20261212/README.md#compatibility).
The tests preserve the current pbrs range check. Applications that
compare accepted input across runtimes need to account for this
difference.

With Rust, protoc 35.1 and Python protobuf 7.35.1 using upb, run the
checks from the repository root. The [Rust consumer](peer.sh) also
compiles and runs the [signed-delta example](../../benchmarks.md#choose-a-packed-integer-type-for-signed-deltas).
Both [Google implementations](peers.py) check its 26-byte and 8-byte
messages. These are serialized sizes for the same five values.

```sh
d=docs/evidence/packed-ten-byte-20261212
# On a cold cache, fetch the locked dependencies for this host once.
cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
cargo test --locked -p pbrs --lib packed_decode
cargo test --locked -p pbrs --test runtime packed_uint64_tenth_byte
bash "$d/peer.sh"   # uses the local Cargo cache
python3 -B "$d/peers.py"
```

On [the test commit `5c5226b`](https://github.com/mingley/pure-protobuf/commit/5c5226b686c82b234f7cf69e0534a3836abe6b08),
the [compatibility suites](../packed-validate-20261212/README.md#compatibility)
passed 355 tests on Rust 1.100 and 294 on Rust 1.85, plus 10 storage
tests with default features disabled. All 13 bundled bindings regenerated
cleanly. The shared Rust suites passed 248 tests with five file and two
scoped exclusions. Six local enum tests passed separately. The
protobuf shim also compiled.

The [Google v35.1 conformance runner](conformance.json) passed 5,631
binary and JSON cases and 909 text cases in each of two required runs
and one recommended run through Edition 2023. That record applies to
the production decoder. The four proposed decoders have separate
checks against the scalar decoder and the new generated fixture.

## Replay

Use Bash and Python 3.11 or newer to read the archived cases. The
report keeps 23 size and width controls separate from 24 layout
cases. For example, `controls/readeight256` uses eight-byte IDs
while `segments/readeight256` uses eight runs of mixed IDs.

```sh
d=docs/evidence/packed-ten-byte-20261212
bash "$d/replay.sh"
```

For a fresh comparison, pick two available CPUs and a new directory.
Use the pinned [proof consumer](../../../tests/proof/codec_benchmark/Cargo.toml),
Rust 1.100.0, protoc 35.1, GNU patch and Valgrind 3.24. The script
uses a temporary index separate from your checkout. Choose `ten`,
`both`, `low` or `outline` to build one pair.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" low "$work/low"
```

We used a shared AMD EPYC 9V74 host and the [previous baseline binaries](../packed-wide-payload-20261212/reuse/controls/).
Between their source `0c9f4b3` and
[`8ce3014`](https://github.com/mingley/pure-protobuf/commit/8ce3014368cef48d0a297627ab58aed276be4d7d),
only tests changed in the compiled sources. Each compressed CSV has
adjacent JSON with executable hashes and cgroup counters. Each capture
shuffles workloads and alternates the peer and revision order. The
repeat on CPU 2 quadruples the iterations per block. Allocation probes
use separate executables. Simulated instructions count the difference
between 1,000 and 500 iterations of the same Callgrind region.

These measurements cover batches on one Linux x86-64 host. Per-call
latency tails, Arm performance, hardware counters, gRPC throughput and
direct C and C++ kernel performance remain outside this comparison.
