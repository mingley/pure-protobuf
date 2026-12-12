# Getting the encoded size after changing an integer

[Write an exact slice](#write-an-exact-slice) · [Results by width](#results-by-width) ·
[Layout checks](#does-code-placement-change-the-result) · [Reproduce](#reproduce)

**For a generated `int64` set to a negative value, editing and asking for
the size fell from 5.32 to 1.24 ns of CPU time.** Prost 0.14.4 took
1.11 ns. The size calculation improved in all 18 pairs at each fixed
width from four through ten bytes and on all three changing inputs.

**Writing the message has different costs.** With a fresh vector and a
mix of all widths, CPU time rose from 22.65 to 23.42 ns. Prost took
17.18 ns. With a reused vector it fell from 11.21 to 10.95 ns against
11.85 ns for Prost. No individual scalar operation reached the 3×
target on these inputs. These are local dev-loop measurements of
generated bindings on one x86-64 VM.

## Write an exact slice

When you already have storage, ask for the **whole message size** after
the last edit. For `syntax = "proto3"; message Id { int64 id = 1; }`,
the key takes one byte. A negative value takes ten more. Setting the
field back to zero omits it entirely.

```rust
use pbrs::Serialize;

let mut message = Id::new();
let mut storage = [0_u8; 11];
for (value, expected) in [(127, 2), (128, 3), (-1, 11), (0, 0)] {
    message.set_id(value);
    let len = message.serialized_len();
    assert_eq!(len, expected);
    let mut dst = &mut storage[..len];
    message.encode(&mut dst).unwrap();
    assert!(dst.is_empty());
    assert_eq!(&storage[..len], message.serialize().unwrap());
}
```

The 11-byte bound assumes only this one field. Size a parsed message
from its actual contents, including unknown fields. If you need owned
bytes, use `serialize()`. If you control the output buffer,
[reuse a vector](../scalar-encode-20261212/README.md#reuse-a-buffer-when-you-control-the-output).

## What changed

The [previous encoder](../varint-writes-20261212/README.md) made wide
writes cheaper but exposed how strongly the size loop depended on
code layout. PK-32i tested whether counting significant bits once
would reduce work after edits, even when the compiler moved the code.
Compare [the base](https://github.com/mingley/pure-protobuf/commit/75b45eb2c2671eee97e4b3953bda3282faa69b3a)
with [the runtime change](https://github.com/mingley/pure-protobuf/commit/f5cf118c2d3440f5d44458ad2d84d09e6b3ffd09).

[`varint_len`](../../../src/wire.rs) still returns one for 0 through
127. Otherwise let `b` be the number of significant bits and `k` the
number of continuation bytes. For a `u64`, `k` is at most nine.
Multiplying `7k + 1 ≤ b ≤ 7k + 7` by nine gives
`64k ≤ 9b < 64(k + 1)`. Shifting `9b` right by six gives exactly `k`.
The result is `1 + k`. Generated code, validation and cache invalidation
stay the same.

A separate shortcut for wide values raised one-byte update-and-write
instructions by 21% in screening. A lookup table saved two instructions
over the arithmetic for multi-byte values, but was slower for two and
three bytes in a six-order screen. Neither trial shipped.

## Results by width

Times are median process CPU nanoseconds per operation. Each of three
logical CPUs ran all six orders of the old pbrs, new pbrs and Prost.
Each block warmed up with 64 operations. Ratios are medians of paired
times, so they can differ from ratios of medians. **Wins** counts pairs
faster than the old pbrs. **≥3×** counts pairs using at most a third of
Prost's CPU time. Higher ratios favor the new pbrs.

Both [generated implementations](../../../tests/proof/codec_benchmark/)
use the same [schema](../../../proto/codec_cases.proto) and alternate
the low bit without changing the wire width. The input column counts
bytes per integer, excluding its tag. The driver checks wire equality
outside the timed loop and consumes the results with `black_box`.

| Case | Work per operation | Output |
| --- | --- | --- |
| `setsize` | Update one ID and ask for `serialized_len` or `encoded_len` | Length |
| `setbuffer` | Update one ID and call `encode` | Cleared preallocated vector |
| `scalar` | Update one ID and call `serialize` or `encode_to_vec` | Fresh vector |
| `batch` | Edit the first of 256 packed IDs and serialize | Fresh vector |

Only the one- and two-byte packed batches met 3× in every pair among
these fixed-width operations. The largest reused-buffer losses were
four and eight bytes. Owned output lost 38 of 54 pairs at widths
eight through ten. The [standalone controls](#does-code-placement-change-the-result)
show why the size improvement alone cannot predict write latency.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setbuffer | 1 | 8.67 | 8.79 | 4.92 | 0.993× | 8/18 | 0.563× | 0/18 |
| setbuffer | 2 | 8.84 | 8.84 | 5.18 | 0.996× | 8/18 | 0.590× | 0/18 |
| setbuffer | 3 | 9.69 | 9.50 | 5.46 | 1.014× | 14/18 | 0.579× | 0/18 |
| setbuffer | 4 | 9.69 | 11.07 | 5.68 | 0.872× | 0/18 | 0.515× | 0/18 |
| setbuffer | 5 | 9.96 | 9.72 | 6.34 | 1.027× | 14/18 | 0.655× | 0/18 |
| setbuffer | 6 | 10.33 | 9.74 | 6.66 | 1.082× | 18/18 | 0.696× | 0/18 |
| setbuffer | 7 | 10.60 | 9.94 | 7.25 | 1.057× | 16/18 | 0.731× | 0/18 |
| setbuffer | 8 | 10.14 | 11.21 | 7.98 | 0.923× | 1/18 | 0.700× | 0/18 |
| setbuffer | 9 | 10.25 | 9.67 | 8.07 | 1.066× | 16/18 | 0.841× | 0/18 |
| setbuffer | 10 | 10.40 | 9.60 | 8.63 | 1.061× | 18/18 | 0.900× | 0/18 |
| scalar | 1 | 24.90 | 24.54 | 10.38 | 1.003× | 10/18 | 0.427× | 0/18 |
| scalar | 2 | 23.79 | 23.89 | 11.01 | 1.003× | 9/18 | 0.460× | 0/18 |
| scalar | 3 | 22.88 | 23.16 | 11.48 | 0.991× | 5/18 | 0.504× | 0/18 |
| scalar | 4 | 23.18 | 23.10 | 12.14 | 1.005× | 11/18 | 0.527× | 0/18 |
| scalar | 5 | 23.08 | 23.05 | 12.41 | 0.988× | 7/18 | 0.537× | 0/18 |
| scalar | 6 | 21.99 | 22.74 | 11.61 | 0.961× | 3/18 | 0.517× | 0/18 |
| scalar | 7 | 22.49 | 22.48 | 11.78 | 0.995× | 5/18 | 0.521× | 0/18 |
| scalar | 8 | 23.19 | 23.39 | 15.18 | 0.984× | 6/18 | 0.660× | 0/18 |
| scalar | 9 | 22.54 | 23.05 | 15.75 | 0.974× | 4/18 | 0.679× | 0/18 |
| scalar | 10 | 22.26 | 22.84 | 16.19 | 0.990× | 6/18 | 0.721× | 0/18 |
| batch | 1 | 274.2 | 277.4 | 910.0 | 0.991× | 6/18 | 3.272× | 18/18 |
| batch | 2 | 301.6 | 302.6 | 1,038.9 | 1.002× | 11/18 | 3.454× | 18/18 |
| batch | 3 | 951.6 | 957.8 | 1,141.3 | 0.999× | 8/18 | 1.179× | 0/18 |
| batch | 4 | 956.7 | 959.4 | 1,057.2 | 0.998× | 9/18 | 1.101× | 0/18 |
| batch | 5 | 1,069.3 | 1,060.8 | 1,214.2 | 1.000× | 8/18 | 1.141× | 0/18 |
| batch | 6 | 1,131.3 | 1,134.7 | 1,366.9 | 1.000× | 9/18 | 1.205× | 0/18 |
| batch | 7 | 1,220.2 | 1,216.1 | 1,499.5 | 1.001× | 11/18 | 1.231× | 0/18 |
| batch | 8 | 922.2 | 925.3 | 1,642.5 | 0.999× | 8/18 | 1.778× | 0/18 |
| batch | 9 | 926.7 | 923.0 | 1,785.0 | 0.996× | 6/18 | 1.928× | 0/18 |
| batch | 10 | 927.0 | 926.8 | 1,943.3 | 1.001× | 10/18 | 2.087× | 0/18 |
| setsize | 1 | 1.66 | 1.59 | 1.11 | 1.051× | 13/18 | 0.703× | 0/18 |
| setsize | 2 | 1.66 | 1.66 | 1.11 | 0.999× | 9/18 | 0.714× | 0/18 |
| setsize | 3 | 1.54 | 1.66 | 1.11 | 1.004× | 11/18 | 0.672× | 0/18 |
| setsize | 4 | 1.96 | 1.25 | 1.11 | 1.565× | 18/18 | 0.889× | 0/18 |
| setsize | 5 | 2.52 | 1.22 | 1.12 | 2.102× | 18/18 | 0.925× | 0/18 |
| setsize | 6 | 3.08 | 1.23 | 1.11 | 2.506× | 18/18 | 0.901× | 0/18 |
| setsize | 7 | 3.62 | 1.52 | 1.12 | 2.452× | 18/18 | 0.759× | 0/18 |
| setsize | 8 | 4.22 | 1.66 | 1.11 | 2.544× | 18/18 | 0.696× | 0/18 |
| setsize | 9 | 4.78 | 1.24 | 1.12 | 3.844× | 18/18 | 0.910× | 0/18 |
| setsize | 10 | 5.32 | 1.24 | 1.11 | 4.232× | 18/18 | 0.896× | 0/18 |

### Changing widths

Each side uses the same [8,192-value sequence](../scalar-encode-20261212/mixed.rs)
for each input. `short` spans one to three bytes, `wide` eight to ten,
and `all` one to ten. All three sizing cases improved in 18/18 pairs.
Owned output improved in 18/18 wide pairs but only 3/18 for all widths.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | short | 2.50 | 1.96 | 1.11 | 1.271× | 18/18 | 0.568× | 0/18 |
| setsize | wide | 6.85 | 1.95 | 1.13 | 3.521× | 18/18 | 0.576× | 0/18 |
| setsize | all | 4.60 | 1.92 | 1.12 | 2.380× | 18/18 | 0.583× | 0/18 |
| setbuffer | short | 10.15 | 10.02 | 9.70 | 1.011× | 13/18 | 0.962× | 0/18 |
| setbuffer | wide | 11.89 | 11.00 | 14.14 | 1.080× | 17/18 | 1.280× | 0/18 |
| setbuffer | all | 11.21 | 10.95 | 11.85 | 1.037× | 15/18 | 1.066× | 0/18 |
| scalar | short | 24.93 | 24.37 | 17.55 | 1.017× | 14/18 | 0.706× | 0/18 |
| scalar | wide | 24.06 | 21.97 | 17.08 | 1.087× | 18/18 | 0.785× | 0/18 |
| scalar | all | 22.65 | 23.42 | 17.18 | 0.970× | 3/18 | 0.747× | 0/18 |

### Controls

`buffer` and `owned` repeat writes after warming an unchanged ID.
The input for `name` and `map` is a string length. For the other rows
it counts packed integers. `widths` cycles through all widths, `emit`
edits a mixed list, `negative` edits negative IDs and `first` includes
parsing before the edit. The `warm` case lets pbrs reuse unchanged
packed bytes. Keep it separate from fresh or edited output.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| buffer | 1 | 7.97 | 7.99 | 3.95 | 1.010× | 10/18 | 0.497× | 0/18 |
| buffer | 2 | 8.11 | 8.01 | 4.48 | 1.019× | 14/18 | 0.560× | 0/18 |
| buffer | 3 | 8.86 | 8.64 | 5.01 | 1.022× | 12/18 | 0.581× | 0/18 |
| buffer | 4 | 8.61 | 8.64 | 4.39 | 1.004× | 10/18 | 0.508× | 0/18 |
| buffer | 7 | 9.22 | 9.07 | 5.86 | 1.003× | 9/18 | 0.647× | 0/18 |
| buffer | 8 | 8.59 | 8.65 | 6.47 | 0.992× | 8/18 | 0.739× | 0/18 |
| buffer | 10 | 8.66 | 8.63 | 7.60 | 0.999× | 9/18 | 0.885× | 0/18 |
| owned | 1 | 20.38 | 20.33 | 9.64 | 0.991× | 6/18 | 0.478× | 0/18 |
| owned | 2 | 20.21 | 20.28 | 10.23 | 0.997× | 7/18 | 0.502× | 0/18 |
| owned | 3 | 20.60 | 20.70 | 10.18 | 0.999× | 9/18 | 0.494× | 0/18 |
| owned | 4 | 20.78 | 20.88 | 10.41 | 1.001× | 9/18 | 0.498× | 0/18 |
| owned | 7 | 20.39 | 20.29 | 11.73 | 1.005× | 9/18 | 0.578× | 0/18 |
| owned | 8 | 20.86 | 20.91 | 15.15 | 1.009× | 10/18 | 0.730× | 0/18 |
| owned | 10 | 20.87 | 21.00 | 16.19 | 1.002× | 10/18 | 0.777× | 0/18 |
| name | 1 | 20.18 | 20.31 | 20.64 | 0.989× | 5/18 | 1.017× | 0/18 |
| name | 16384 | 218.19 | 218.35 | 217.08 | 0.995× | 6/18 | 0.993× | 0/18 |
| map | 16384 | 251.94 | 251.27 | 257.81 | 1.003× | 9/18 | 0.967× | 0/18 |
| widths | 256 | 899.3 | 903.7 | 1,293.5 | 0.999× | 8/18 | 1.438× | 0/18 |
| emit | 64 | 173.88 | 174.49 | 270.73 | 0.997× | 8/18 | 1.542× | 0/18 |
| negative | 256 | 932.5 | 928.9 | 1,936.6 | 1.005× | 14/18 | 2.083× | 0/18 |
| first | 64 | 532.16 | 525.07 | 548.17 | 1.006× | 11/18 | 1.048× | 0/18 |
| warm | 64 | 21.45 | 20.94 | 268.76 | 1.024× | 13/18 | 12.865× | 18/18 |

## Instructions and allocations

All eight targeted size checks (three to ten bytes) cut instructions
by 22.6–63.6%. Across 94 primary cases the largest increase was 0.57%
for `map` with a one-byte string. Allocation counts and requested
bytes stayed identical to the base for all 94 and in 1,820 additional
packed checks. This meets the [dev-loop rule](../../plan/world-class/README.md).
Revert for any wire mismatch or a reproducible break of that rule.

Ir is the difference in Callgrind instruction counts for 2,048 and
1,024 iterations divided by 1,024, rounded here. The last columns give
allocation requests and total requested bytes per operation in two
independent 1,024-iteration checks. Both checks must agree.

| Operation | Bytes | Before Ir | After Ir | Change | Prost Ir | pbrs calls / B | Prost calls / B |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | 1 | 19 | 18 | -5.2% | 16 | 0 / 0 | 0 / 0 |
| setsize | 2 | 26 | 24 | -7.7% | 16 | 0 / 0 | 0 / 0 |
| setsize | 3 | 31 | 24 | -22.6% | 16 | 0 / 0 | 0 / 0 |
| setsize | 4 | 36 | 24 | -33.3% | 16 | 0 / 0 | 0 / 0 |
| setsize | 5 | 41 | 24 | -41.5% | 16 | 0 / 0 | 0 / 0 |
| setsize | 6 | 46 | 24 | -47.8% | 16 | 0 / 0 | 0 / 0 |
| setsize | 7 | 51 | 24 | -52.9% | 16 | 0 / 0 | 0 / 0 |
| setsize | 8 | 56 | 24 | -57.1% | 16 | 0 / 0 | 0 / 0 |
| setsize | 9 | 61 | 24 | -60.7% | 16 | 0 / 0 | 0 / 0 |
| setsize | 10 | 66 | 24 | -63.6% | 16 | 0 / 0 | 0 / 0 |
| setbuffer | 1 | 71 | 70 | -1.4% | 70 | 0 / 0 | 0 / 0 |
| setbuffer | 2 | 85 | 82 | -3.5% | 83 | 0 / 0 | 0 / 0 |
| setbuffer | 3 | 127 | 119 | -6.3% | 93 | 0 / 0 | 0 / 0 |
| setbuffer | 4 | 132 | 119 | -9.8% | 104 | 0 / 0 | 0 / 0 |
| setbuffer | 5 | 143 | 125 | -12.6% | 117 | 0 / 0 | 0 / 0 |
| setbuffer | 6 | 150 | 127 | -15.3% | 125 | 0 / 0 | 0 / 0 |
| setbuffer | 7 | 157 | 129 | -17.8% | 136 | 0 / 0 | 0 / 0 |
| setbuffer | 8 | 153 | 120 | -21.6% | 145 | 0 / 0 | 0 / 0 |
| setbuffer | 9 | 158 | 120 | -24.0% | 154 | 0 / 0 | 0 / 0 |
| setbuffer | 10 | 162 | 119 | -26.5% | 160 | 0 / 0 | 0 / 0 |
| scalar | 1 | 211 | 210 | -0.5% | 165 | 1 / 2 | 1 / 2 |
| scalar | 2 | 225 | 222 | -1.3% | 178 | 1 / 3 | 1 / 3 |
| scalar | 3 | 267 | 259 | -3.0% | 188 | 1 / 4 | 1 / 4 |
| scalar | 4 | 272 | 259 | -4.8% | 199 | 1 / 5 | 1 / 5 |
| scalar | 5 | 283 | 265 | -6.4% | 212 | 1 / 6 | 1 / 6 |
| scalar | 6 | 290 | 267 | -7.9% | 220 | 1 / 7 | 1 / 7 |
| scalar | 7 | 297 | 269 | -9.4% | 231 | 1 / 8 | 1 / 8 |
| scalar | 8 | 296 | 263 | -11.1% | 243 | 1 / 9 | 1 / 9 |
| scalar | 9 | 301 | 263 | -12.6% | 252 | 1 / 10 | 1 / 10 |
| scalar | 10 | 305 | 262 | -14.1% | 258 | 1 / 11 | 1 / 11 |

The [before](base.svg) and [after](candidate.svg) profiles include
200,000 ten-byte size checks and 64 warmups. The inlined measurement
fell from 13,205,918 to 4,803,165 instructions. The CPU executable's
text section shrank from 481,160 to 480,620 bytes. Its BSS grew by
544 bytes and data stayed at 18,248 bytes.

## Does code placement change the result?

The old ten-byte loop took 4.33–6.49 ns depending on where the linker
placed it. The bit scan took 1.69–1.71 ns. This separate [generated
consumer](../varint-writes-20261212/layout.rs) ran on three logical
CPUs, with four rotations of the offsets and alternating build order.
Each sample measured four million edits after 1,024 warmups. Here the
unit is **wall ns per edit and size check**, with each median based
on 12 samples. The two builds place the hot instruction at different
addresses even for the same start of `.text`.

| Linker offset | 1 byte before → after | 3 bytes before → after | 10 bytes before → after |
| ---: | ---: | ---: | ---: |
| 0 | 1.69 → 1.67 | 1.99 → 1.69 | 4.40 → 1.69 |
| 16 | 1.71 → 1.69 | 1.99 → 1.73 | 4.33 → 1.71 |
| 32 | 1.69 → 1.68 | 2.49 → 1.73 | 6.49 → 1.71 |
| 48 | 1.70 → 1.70 | 1.99 → 1.72 | 4.54 → 1.70 |

The [second standalone consumer](output.rs) repeated the edits with
600,000 writes per sample. It returned fresh vectors or cleared one
11-byte vector. Four-byte reused writes improved in 40/48 pairs and
eight-byte writes in 47/48. They improved in only 0/18 and 1/18 in
the larger driver. One-byte reuse lost 34/48 pairs here. Owned writes
at widths eight through ten improved in 82/144 pairs. The standalone
build has a different driver, linking and buffer capacity, so these
results cannot isolate the cause of the write differences.

[Size samples and instruction addresses](placements.json) ·
[Write samples and binary hashes](output.json)

## Next experiment

Profile a single edited three-byte ID with owned output. The
[previous profiles](../varint-writes-20261212/README.md#next-experiment)
found similar allocator costs. Both sides still request four bytes
once, yet pbrs uses 259 instructions against 188. Measure the cost of
[computing size and writing](../../../src/gen_support.rs) with empty
and populated unknown fields. Include malformed inputs in validation,
preserve unknown bytes, size limits and cache invalidation, and retain
the changing-width and placement controls. Recheck the four- and
eight-byte buffer losses in both consumers before claiming a write
improvement.

## Compatibility

The [runtime tests](../../../tests/runtime.rs) compare sizes and output
to independent base-128 division on 12,546 inputs, exercise exact
slices and edits, and now cover all four field key width transitions.
A separate `build.rs` consumer using `pbrs::codegen::compile_protos`
matched `protoc` 35.1 and cross-decoded 10,498 packed values each of
`int32`, `int64`, `sint64` and `uint64`. Another 10,498 edits to an
`Id` checked exact slices, owned output and parsing. The concatenated
68,430 bytes matched Google encoding of the 10,496 nonzero values as
unpacked repeated field 1. The example above also ran separately.

On clean `f5cf118` the [Google v35.1 conformance runner](conformance.json)
passed 5,631 binary/JSON and 909 text cases twice with required checks
and once with recommended checks. There were zero skips and failures.
The [shared Rust test](../../../scripts/test-rust-out-shared.sh) passed
248 cases from 19 upstream suites and one local regression suite, with
five file and two scoped exclusions. Edition 2024, ARM runtime
performance, latency tails, direct C/C++ comparisons, gRPC and
release qualification are outside this measurement.

## Reproduce

Replay the [baseline](before.json), [94 cases](samples.json),
[fixed inputs](orders.json), [changing widths](mixed.json),
[allocation sweep](sweep.json) and both layout checks with Python 3.10+
from a checkout containing this report.

```bash
repo=$PWD
proof=$repo/docs/evidence/varint-size-20261212
previous=$proof/../varint-writes-20261212
for part in before samples orders mixed sweep; do
  python3 -B "$proof/sizing.py" "$part" || exit 1
done
python3 -B "$proof/placements.py"
python3 -B "$proof/output.py"
```

A fresh run needs at least three available Linux CPUs. This capture
used an AMD EPYC 9V74 VM, Rust 1.100.0, protoc 35.1, Valgrind 3.24.0
and Python 3.12. The [locked driver](../../../tests/proof/codec_benchmark/)
uses thin LTO and one codegen unit. The baseline reused the previous
encoder's executables after checking the archived sources matched.
Only `src/wire.rs` differed in the two exported source trees. Prost
runs from the baseline executable throughout. Paths and compiler
versions can change fingerprints and layout.

```bash
base=75b45eb2c2671eee97e4b3953bda3282faa69b3a
candidate=f5cf118c2d3440f5d44458ad2d84d09e6b3ffd09
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$previous/build.sh" "$repo" base "$base"
  python3 -B "$proof/sizing.py" before --run
  bash "$previous/build.sh" "$repo" candidate "$candidate"
  bash "$proof/../scalar-encode-20261212/mixed.sh"
  for part in samples orders mixed sweep; do
    python3 -B "$proof/sizing.py" "$part" --run
  done
  size base.cpu candidate.cpu
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs setsize 10 200000
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$name.flame" > "$name.txt"
  done
)
```

For the placement checks use GNU binutils and a linker supporting
`--section-start` on Linux x86-64. The script checks for the old shift
and a new bit scan. Inspect the assembly first if a different compiler
produces a different instruction sequence.

```bash
(
  set -eu
  for side in base candidate; do
    rev=$base
    if [ "$side" = candidate ]; then rev=$candidate; fi
    tree="$scratch/tree-$side"
    git -C "$repo" worktree add --detach "$tree" "$rev"
    mkdir -p "$scratch/size/$side" "$scratch/write/$side"
    (cd "$scratch/size/$side" && bash "$previous/layout.sh" "$tree" "$rev")
    (cd "$scratch/write/$side" && bash "$previous/layout.sh" "$tree" "$rev" "$proof/output.rs")
    git -C "$repo" worktree remove "$tree"
  done
  (cd "$scratch/size" && python3 -B "$proof/placements.py" --run)
  (cd "$scratch/write" && python3 -B "$proof/output.py" --run)
)
```

Run the compatibility checks from the runtime revision. The local run
reused the pinned runner (SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`)
with `--maximum_edition 2023` and added `--enforce_recommended` on
the third pass. [The conformance script](../../../scripts/conformance.sh)
builds it from source. The embedded ARM check only compiles.

```bash
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel --test google_shared
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
bash scripts/test-rust-out-shared.sh --offline
```
