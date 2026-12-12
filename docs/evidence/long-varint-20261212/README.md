# Encoding wide integers in generated Rust messages

[Choose an integer type](../../guides/codegen.md#choose-a-type-for-negative-numbers) ·
[Results by width](#repeated-cpu-measurements) · [Reproduce](#reproduce)

Editing and serializing 256 negative `int64` values took **1,005 ns**
of process CPU, down from 2,178 ns. Prost 0.14.4 took 1,910 ns.
The median paired advantage over Prost was **1.904×** for these
negatives and **2.023×** for a mix of positive and negative IDs.
All 18 pairs improved against the previous pbrs for both inputs.

**One wide integer still costs more.** With a single ten-byte value,
the pbrs median rose from 21.66 to 22.19 ns, with 14 losses in 18
pairs. Prost took 16.24 ns. Eight- and nine-byte scalars also slowed
by about 0.75 ns despite fewer instructions and the same allocation.
These local dev-loop results cover generated Rust bindings. They do
not establish the 3× goal, kernel performance or gRPC throughput.

## Remaining work

1. Profile a generated `Id` with caller-owned output. Compare
   `pbrs::Serialize::encode` and `prost::Message::encode` on equally
   preallocated vectors. Keep the current owned-output comparison.
   Measure the setter, size calculation and write separately for each
   width. Check whether the new scalar cost appears in the write alone.
2. At 256 IDs the one- and two-byte batches already took less than a
   third of Prost’s CPU time in every pair. Three- through seven-byte
   batches took more CPU than Prost. Profile the short loop and its
   variable-length slice copy with the same controls before expanding
   the encoder again.
3. A 256-negative-ID edit still needed five allocation requests against
   one for Prost. Evaluate direct emission into the final message
   separately, including cached reads and first edits after parsing.

## What changed

PK-32f · A1, A13 and A15 · December 12, 2026. The [previous profile](../packed-output-20261212/README.md#where-the-time-goes)
identified a cost after the allocation reduction. At
[`3f51fc3`](https://github.com/mingley/pure-protobuf/commit/3f51fc318ef9e8ef395b96cc5361c52f5a17d66c),
encoding a negative `int64` took the full loop every time. A value with
bit 63 set always needs ten bytes. Knowing the output length lets us
construct those bytes directly.

[`c905720`](https://github.com/mingley/pure-protobuf/commit/c9057205577e2f3334751df35e64a778ab17b5dd) splits
the low 56 bits into two 28-bit groups, four 14-bit groups and finally
eight 7-bit groups. Each split opens space for the continuation bits.
For eight bytes, only the first seven groups continue. For nine, the
original high byte supplies the final group. For ten, that high byte
also supplies the ninth continuation bit and the last byte is `01`.
Using `to_le_bytes()` keeps this independent of host byte order.

The encoder still makes one slice write. Values requiring three to
seven bytes skip two guaranteed continuation checks. The one- and
two-byte paths stay inline and unchanged. The new work stays in the
[existing out-of-line function](../../../src/wire.rs), with no new
unsafe code, dependencies or architecture-specific intrinsics.

### Where the time goes

[Before profile](base.svg) · [After profile](candidate.svg)

For 256 negative IDs, Callgrind attributed 72 instructions per ID
directly to `wire.rs` before and 36 after. Including callees, the cost
fell from 99.65 to 48.68. The generated operation went from 30,865
instructions to 17,818. The CPU executable’s `text` size grew by 352
bytes, from 431,849 to 432,201.

Two simpler versions did less work in Callgrind without delivering
comparable CPU savings. One emitted the ten bytes individually into
a fixed array. The other used eight shifts and masks for the first
word. In short six-order screens on 256 negatives, their median CPU
times were within 4% of the original. A split version covering only ten
bytes helped that batch but lost all 18 pairs at eight bytes, rising
from 2,092 to 2,138 ns. Using the same split at eight and nine bytes
addresses that regression. The tables cover only the final build.
The intermediate runs are exploratory and outside the acceptance data.

## What the comparison measures

The [generated driver](widths.rs) changes the low bit of a single
`int64` or the first element of a packed field and produces a new owned
byte vector on each iteration. Outputs are read through `black_box`
and dropped inside the timing window. Both peers use default generated
bindings. These messages contain only numbers. They have no UTF-8 or
nested payload validation to defer. Both peers check byte equality
before timing. The build also runs an odd number of edits so the final
value differs from the initial one.

- For `scalar` and `batch`, the number is the **wire width**. Each
  batch has 256 values of the same width. The largest positive value
  for that width starts the sequence. Ten-byte cases use `-1`.
- For other operations the number is the **ID count**. `negative` uses
  consecutive IDs starting at `-1` and counting down. `widths` cycles
  through one to ten bytes. `emit` negates every third index starting
  at zero. All three change one ID and serialize on every iteration.
- `cached` replaces the whole field and serializes it. `first` parses,
  edits and serializes. `roundtrip` parses a three-value destination,
  replaces its field and serializes. `warm` serializes an unchanged
  message, where pbrs can reuse the packed payload. That control cannot
  stand in for encoding an edited message.

### Repeated CPU measurements

[Raw paired CPU and wall times](orders.json) · [Run order and iteration counts](orders.py)

Each row has 18 blocks, one for each of the six peer orders on CPUs 2,
3 and 4. Every process warms up for 64 iterations. CPU numbers are
medians in nanoseconds per operation. Wins count blocks where the new
pbrs used less CPU than the old pbrs. Each paired ratio divides Prost
0.14.4 CPU time by new pbrs CPU time in the same block. Larger is better
for pbrs. Only the last column counts blocks meeting the 3× target.

| Case | Width or count | CPU ns before / after / Prost | Wins | Ratio min / median / max | ≥3× |
| --- | ---: | ---: | ---: | ---: | ---: |
| scalar | 1 | 21.06 / 20.56 / 10.29 | 15/18 | 0.481 / 0.502 / 0.860 | 0/18 |
| scalar | 2 | 20.22 / 20.20 / 10.80 | 12/18 | 0.510 / 0.537 / 0.556 | 0/18 |
| scalar | 3 | 21.89 / 21.87 / 11.37 | 9/18 | 0.493 / 0.520 / 0.665 | 0/18 |
| scalar | 4 | 22.04 / 22.07 / 11.93 | 11/18 | 0.515 / 0.541 / 0.566 | 0/18 |
| scalar | 5 | 21.87 / 21.61 / 12.34 | 13/18 | 0.520 / 0.569 / 0.590 | 0/18 |
| scalar | 6 | 21.68 / 21.32 / 11.42 | 13/18 | 0.506 / 0.540 / 0.574 | 0/18 |
| scalar | 7 | 21.67 / 21.53 / 11.69 | 9/18 | 0.521 / 0.541 / 0.594 | 0/18 |
| scalar | 8 | 21.20 / 21.94 / 15.01 | 3/18 | 0.648 / 0.689 / 0.879 | 0/18 |
| scalar | 9 | 21.53 / 22.28 / 15.69 | 0/18 | 0.630 / 0.708 / 0.720 | 0/18 |
| scalar | 10 | 21.66 / 22.19 / 16.24 | 4/18 | 0.582 / 0.736 / 0.847 | 0/18 |
| batch | 1 | 272.24 / 273.53 / 914.68 | 7/18 | 3.165 / 3.354 / 3.717 | 18/18 |
| batch | 2 | 300.99 / 297.11 / 1038.27 | 10/18 | 3.103 / 3.484 / 3.700 | 18/18 |
| batch | 3 | 1928.85 / 1926.10 / 1114.41 | 12/18 | 0.513 / 0.581 / 0.609 | 0/18 |
| batch | 4 | 1933.05 / 1934.98 / 1053.78 | 8/18 | 0.433 / 0.544 / 0.555 | 0/18 |
| batch | 5 | 2021.99 / 2021.53 / 1206.30 | 8/18 | 0.587 / 0.597 / 0.667 | 0/18 |
| batch | 6 | 2023.66 / 2022.92 / 1354.51 | 6/18 | 0.655 / 0.667 / 0.717 | 0/18 |
| batch | 7 | 2093.31 / 2083.69 / 1487.06 | 9/18 | 0.642 / 0.713 / 0.728 | 0/18 |
| batch | 8 | 2091.78 / 989.14 / 1632.12 | 18/18 | 1.587 / 1.653 / 1.832 | 0/18 |
| batch | 9 | 2203.28 / 994.87 / 1776.98 | 18/18 | 1.683 / 1.784 / 1.807 | 0/18 |
| batch | 10 | 2194.00 / 1000.31 / 1921.67 | 18/18 | 1.518 / 1.931 / 1.980 | 0/18 |
| negative | 64 | 598.01 / 326.86 / 480.94 | 18/18 | 1.428 / 1.467 / 1.577 | 0/18 |
| negative | 256 | 2178.19 / 1004.63 / 1910.11 | 18/18 | 1.810 / 1.904 / 2.032 | 0/18 |
| emit | 64 | 265.35 / 184.73 / 269.54 | 18/18 | 1.383 / 1.445 / 1.491 | 0/18 |
| emit | 256 | 877.58 / 547.39 / 1111.73 | 18/18 | 1.948 / 2.023 / 2.136 | 0/18 |
| cached | 64 | 268.92 / 190.89 / 277.55 | 18/18 | 1.037 / 1.449 / 1.570 | 0/18 |
| warm | 64 | 21.02 / 21.15 / 267.76 | 5/18 | 11.121 / 12.587 / 14.264 | 18/18 |
| first | 64 | 598.08 / 528.42 / 543.74 | 18/18 | 0.966 / 1.027 / 1.065 | 0/18 |
| widths | 256 | 1691.51 / 1237.15 / 1274.43 | 18/18 | 0.529 / 1.030 / 1.056 | 0/18 |
| roundtrip | 64 | 392.86 / 310.75 / 340.14 | 18/18 | 1.038 / 1.097 / 1.114 | 0/18 |

### Instruction and allocation checks

The [before capture](before.json) and [main comparison](samples.json)
record binary hashes, CPU and wall times, allocation counters and
Callgrind totals. This separate run used CPU 4 with all six orders and
100,000 iterations per timing, or 50,000 for string copies and round
trips. Ir is the difference in instruction counts between 2,048 and
1,024 iterations divided by 1,024. Requests and bytes use two matching
windows of 1,024 operations. A reallocation counts the full new size.
These numbers do not measure peak memory.

The local dev-loop check requires at least 2% fewer instructions on
ten-byte scalar and batch cases and on 64 and 256 negative IDs. It
rejects any increase over 1% in Ir, requests or requested bytes across
the 46 cases. All passed. The [allocation sweep](sweep.json) also
verified identical calls and bytes for seven distributions at every
length from 1 through 260. Three-, four- and five-byte batches added
about one, one and two instructions per batch respectively, each below
0.01%. The table shows selected cases, rounding Ir to whole numbers.
Run the replay below to see all 46 cases.

| Case | Width or count | CPU ns before / after / Prost | Ir before / after / Prost | Requests pbrs / Prost | Bytes pbrs / Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| scalar | 1 | 20.92 / 20.69 / 10.46 | 190 / 190 / 165 | 1 / 1 | 2 / 2 |
| scalar | 2 | 19.97 / 20.24 / 10.96 | 204 / 204 / 178 | 1 / 1 | 3 / 3 |
| scalar | 5 | 21.83 / 21.55 / 12.66 | 286 / 286 / 212 | 1 / 1 | 6 / 6 |
| scalar | 8 | 21.13 / 22.12 / 15.08 | 319 / 276 / 243 | 1 / 1 | 9 / 9 |
| scalar | 9 | 21.56 / 21.79 / 16.20 | 330 / 281 / 252 | 1 / 1 | 10 / 10 |
| scalar | 10 | 21.68 / 22.08 / 16.16 | 337 / 286 / 258 | 1 / 1 | 11 / 11 |
| batch | 1 | 274.00 / 272.65 / 899.09 | 4544 / 4544 / 11755 | 2 / 1 | 515 / 259 |
| batch | 2 | 300.05 / 298.68 / 1032.27 | 6295 / 6295 / 15083 | 2 / 1 | 1027 / 515 |
| batch | 5 | 2018.77 / 2014.55 / 1215.38 | 24656 / 24658 / 24032 | 4 / 1 | 4867 / 1283 |
| batch | 8 | 2086.19 / 988.60 / 1629.62 | 28568 / 17560 / 31200 | 4 / 1 | 5635 / 2051 |
| batch | 9 | 2201.89 / 983.11 / 1767.46 | 30356 / 17821 / 33504 | 5 / 1 | 6627 / 2307 |
| batch | 10 | 2225.34 / 1003.59 / 1942.29 | 30867 / 17820 / 35040 | 5 / 1 | 7363 / 2563 |
| negative | 64 | 597.59 / 329.82 / 482.87 | 8938 / 5683 / 8873 | 5 / 1 | 1843 / 643 |
| negative | 256 | 2201.28 / 999.20 / 1964.16 | 30865 / 17818 / 35038 | 5 / 1 | 7363 / 2563 |
| emit | 64 | 274.48 / 190.17 / 271.99 | 4289 / 3221 / 5005 | 3 / 1 | 640 / 256 |
| emit | 256 | 891.15 / 553.78 / 1133.13 | 14418 / 10086 / 20755 | 4 / 1 | 4693 / 1109 |
| cached | 64 | 276.56 / 191.39 / 278.54 | 4382 / 3314 / 5096 | 3 / 1 | 640 / 256 |
| warm | 64 | 20.90 / 21.49 / 267.65 | 262 / 262 / 5001 | 1 / 1 | 256 / 256 |
| first | 64 | 606.69 / 534.57 / 545.13 | 9428 / 8360 / 9876 | 7 / 6 | 1784 / 1248 |
| widths | 256 | 1686.76 / 1227.43 / 1300.95 | 22327 / 18602 / 24345 | 4 / 1 | 4983 / 1399 |
| roundtrip | 64 | 387.91 / 310.94 / 342.34 | 6100 / 5032 / 6123 | 7 / 3 | 1320 / 800 |

## Correctness and portability

The [runtime tests](../../../tests/runtime.rs) compare 12,546 inputs
against an independent base-128 encoder using division and remainder.
They cover power-of-two boundaries, single cleared bits and deterministic
mixed bit patterns. A recording sink checks one write per value. An
exactly sized slice checks both sentinels. Generated fields check
negative `int32`, minimum `int64`, high-bit `uint64` and ZigZag encoding.

A standalone `build.rs` consumer used `pbrs::codegen::compile_protos`.
For packed `int64` values `[-1, i64::MIN, i64::MAX, 0, 1, 127, 128, 16383, 16384, (1 << 49) - 1, 1 << 49, (1 << 56) - 1, 1 << 56]`,
`protoc --encode` and Rust produced the same 73 bytes. Each decoded the
other’s output. We also checked the [signed field guide](../../guides/codegen.md#choose-a-type-for-negative-numbers)
with both types. With `-1` alone in field 1, the messages took twelve
and three bytes. The Rust consumer used these two schemas in one file.

```proto
syntax = "proto3";
message Ids { repeated int64 ids = 1; }
message Deltas { repeated sint64 values = 1; }
```

The [Google v35.1 conformance report](conformance.json) covers the
native test program through Edition 2023. Both required passes and
the recommended pass completed all 6,540 cases. The shared Rust
consumer passed 248 tests in 19 upstream suites and one local suite.
The [inventory and exclusions](../../../scripts/test-rust-out-shared.sh)
list five omitted files and two scoped exclusions. Edition 2024,
the separate Google test program and the direct C/C++ kernel targets
remain separate. The embedded ARM check compiled the alloc-only path.
Runtime measurements are x86-64 only.

## Reproduce

Replay the recorded results from the repository root without compiling.

```bash
proof=docs/evidence/long-varint-20261212
for capture in before samples sweep; do
  python3 -B "$proof/measure_widths.py" "$capture"
done
python3 -B "$proof/orders.py"
```

New measurements require a Linux checkout with both commits, the locked
dependencies and three allowed CPUs. This run used an AMD EPYC 9V74 VM,
rustc 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12.14.
The [build script](build.sh) uses the [locked consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
and the same generated [schema](../../../proto/codec_cases.proto) on both
revisions. The Prost reference runs in the base executable. CPU and
allocation builds are separate. Rebuilding both revisions
from Git archives reproduced all four executable hashes in the same
paths. Debug info can include absolute paths.

```bash
repo=$PWD
proof=$repo/docs/evidence/long-varint-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/measure_widths.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/measure_widths.py" sweep --run
  python3 -B "$proof/measure_widths.py" samples --run
  python3 -B "$proof/orders.py" --run
  size base.cpu candidate.cpu
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs negative 256 2000
    callgrind_annotate --inclusive=yes "$name.flame" > "$name.txt"
  done
)
```

For the instruction breakdown, subtract the counts at 1,024 iterations
from those at 2,048 and divide by 1,024. The source file counts exclude
callees. The call edge includes them.

```bash
for name in base candidate; do
  for n in 1024 2048; do
    trace="$scratch/$name.negative.256.$n.out"
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$trace" |
      grep 'src/wire.rs:pbrs::wire::encode_varint_slow'
    grep -A2 '^cfn=pbrs::wire::encode_varint_slow' "$trace"
  done
done
```

Run the affected checks from the root. For conformance we used the pinned
v35.1 runner and the three passes in [the repository script](../../../scripts/conformance.sh).

```bash
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test google_shared --test upb_kernel
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
bash scripts/test-rust-out-shared.sh --offline
bash scripts/conformance.sh
```
