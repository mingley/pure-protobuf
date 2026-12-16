# Passing an owned string to a generated message

**An 80-byte `Box<str>` now takes 13.63 ns of CPU, down from 22.29 ns.**
The setter takes the allocation from the caller. Prost still takes 11.00 ns.
All six long, exact-size owned cases improved in at least 95 of 96 pairs
against the prior build. A borrowed 26-byte value used **5.8% more CPU**.

[Benchmark overview](../../benchmarks/README.md#generated-rust) ·
[Before](https://github.com/mingley/pure-protobuf/commit/ee944ee9643b57af38020c7d9d5afebb8cc7d3cf) ·
[After](https://github.com/mingley/pure-protobuf/commit/e4daeed4ae7a4899982790ac23e0992ed3b4ac42) ·
[Replay](#replay)

## Generated name field

The [consumer](input.rs) prepares equivalent batches of inputs outside
the timer. Each operation moves one input into a fresh generated `Name`,
observes the field as bytes and drops the message. pbrs calls `set_name`.
Prost 0.14.4 initializes its public `String` field with `input.into()`.
Both write and read the same wire bytes before timing.

- `owned` and `boxed` supply an exact-size `Cow::Owned` and `Box<str>`.
- `borrowed` supplies `Cow::Borrowed`. `string` moves a `String` directly.
- `spare` supplies `Cow::Owned` with capacity `2 × length + 64`. Prost
  retains the input capacity. pbrs avoids retaining it, which can require
  copying. The target table excludes these six memory controls.

Each column shows median process CPU ns per operation. Ratios and changes
take the median **after pairing**. Values above 1× favor pbrs. The Prost
column uses the peer linked into the updated executable. Wins count
improvements over previous pbrs.

| Input | Bytes | Before | After | Prost | CPU change | Wins vs before | Prost / after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| owned | 0 | 10.78 | 10.43 | 6.71 | -2.9% | 66/96 | 0.644× |
| owned | 3 | 15.41 | 15.24 | 12.00 | -0.3% | 52/96 | 0.780× |
| owned | 26 | 15.51 | 15.32 | 11.98 | -1.4% | 51/96 | 0.786× |
| owned | 27 | 20.13 | 13.84 | 11.98 | -31.1% | 95/96 | 0.869× |
| owned | 80 | 21.26 | 13.76 | 12.04 | -35.2% | 96/96 | 0.876× |
| owned | 4096 | 200.44 | 86.52 | 84.35 | -56.7% | 96/96 | 0.972× |
| boxed | 0 | 7.24 | 7.21 | 6.89 | +0.1% | 47/96 | 0.924× |
| boxed | 3 | 14.84 | 14.61 | 11.05 | -1.6% | 59/96 | 0.752× |
| boxed | 26 | 15.52 | 15.61 | 11.10 | +1.1% | 43/96 | 0.715× |
| boxed | 27 | 21.32 | 13.47 | 11.00 | -37.0% | 96/96 | 0.814× |
| boxed | 80 | 22.29 | 13.63 | 11.00 | -39.1% | 96/96 | 0.804× |
| boxed | 4096 | 202.76 | 87.72 | 85.08 | -56.4% | 96/96 | 0.967× |
| borrowed | 0 | 10.68 | 10.45 | 6.98 | -1.3% | 55/96 | 0.675× |
| borrowed | 3 | 10.69 | 10.77 | 13.51 | -0.2% | 50/96 | 1.263× |
| borrowed | 26 | 11.32 | 12.05 | 13.07 | +5.8% | 22/96 | 1.086× |
| borrowed | 27 | 15.21 | 15.18 | 12.78 | -1.8% | 57/96 | 0.849× |
| borrowed | 80 | 15.97 | 15.49 | 14.19 | -3.7% | 69/96 | 0.911× |
| borrowed | 4096 | 61.37 | 61.34 | 58.87 | +0.0% | 47/96 | 0.957× |
| spare | 0 | 14.23 | 14.33 | 11.96 | -0.3% | 50/96 | 0.846× |
| spare | 3 | 15.40 | 15.12 | 12.08 | -1.6% | 63/96 | 0.796× |
| spare | 26 | 15.63 | 15.66 | 11.73 | +0.2% | 44/96 | 0.748× |
| spare | 27 | 20.04 | 19.92 | 12.02 | -0.6% | 55/96 | 0.603× |
| spare | 80 | 32.47 | 32.69 | 21.55 | +0.1% | 45/96 | 0.661× |
| spare | 4096 | 298.45 | 291.31 | 154.29 | -2.2% | 60/96 | 0.541× |
| string | 0 | 10.72 | 10.67 | 6.63 | -0.6% | 52/96 | 0.627× |
| string | 3 | 15.29 | 15.45 | 10.51 | +0.8% | 46/96 | 0.684× |
| string | 26 | 15.78 | 15.62 | 10.43 | -1.8% | 58/96 | 0.671× |
| string | 27 | 13.76 | 13.90 | 10.46 | +0.6% | 43/96 | 0.758× |
| string | 80 | 13.75 | 13.72 | 10.51 | -0.3% | 51/96 | 0.763× |
| string | 4096 | 86.82 | 86.75 | 84.40 | +0.2% | 46/96 | 0.971× |

## Where the work went

The [runtime](../../../src/string.rs) checks the inline limit first.
Long owned values with exactly enough capacity can move their bytes.
A box already has the right length. The inline path still copies up to
26 bytes. [Tests](../../../tests/runtime.rs) check the address of the
stored bytes across replacements, spare capacity, Unicode and wire
round trips. The ownership regression test fails before the change.

| Input | Instructions before → after | Heap requests per operation |
| --- | ---: | ---: |
| Owned `Cow`, 80 B | 355 → 211 | 1 → 0 |
| `Box<str>`, 80 B | 344 → 206 | 1 → 0 |
| `Box<str>`, 26 B | 230 → 232 | 0 → 0 |
| Borrowed `Cow`, 26 B | 125 → 123 | 0 → 0 |
| Owned `Cow` with spare capacity, 80 B | 476 → 472 | 1 → 1 |

[Before](base.svg) and [after](candidate.svg) flamegraphs show the 80-byte
box in batches of 512. Inclusive instructions in `set_name` fell from
92,160 to 21,504 (52% to 20% of the window). [Counts and executable hashes](counts.json)
include 256- and 512-operation totals. Subtract them and divide by 256
for guest instructions per operation. Separate counting binaries measure
allocation requests and bytes, excluding input preparation. The largest
instruction increase was 0.87% for a 26-byte box. No input needed more
allocations. Recheck the inline path if a real caller regresses. Revert
if a primary control adds over 1% instructions or the allocation savings
disappear on the matched build.

## Replay

These dev-loop measurements use Linux x86-64 on one shared AMD EPYC 9V74
VM, CPU 2, Rust 1.100.0, protoc 35.1 and Callgrind 3.24.0. Each of the
[initial](timing.json.gz), [repeat](repeat.json.gz), [rebuild](rebuild.json.gz)
and [rebuild repeat](rebuild-repeat.json.gz) captures contains 24 shuffled
blocks with balanced build and peer order. The fresh rebuild reproduced
all four executable hashes and all allocation and instruction counts. One batch
warms the process. The timed work uses 96 batches of 1,024 operations or
12 batches of 256 at 4 KiB. Each sample includes CPU and elapsed ns.
No serialization, parsing or input preparation is timed.

Check the stored results from the repository root with Python 3.12.
The optional fresh run needs the dependencies for
[the proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
cached locally. It checks both generated files by hash and recompiles the
runtime with std, reflection, JSON and text support, without the bundled
conformance messages. Both consumers use the same generated code and
dependencies with thin LTO. The output directory must be new.

```sh
d=docs/evidence/owned-string-inputs
bash "$d/replay.sh"
python3 -B docs/benchmarks/test_targets.py
CPU=2 bash "$d/replay.sh" target/new-string-comparison
```
