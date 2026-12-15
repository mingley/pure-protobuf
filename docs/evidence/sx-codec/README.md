# How pbrs compares on SX's protobuf messages

**Local dev-loop · December 15, 2026 · [Run the benchmark](../../../bench/sx/README.md)**

The locked comparison favored pbrs in **eight of ten codec operations**.
Each of those eight led in all three repeats. Prost 0.14.6 decoded
`Small` in 84.94 ns versus 91.82 ns for pbrs. It also led by 0.4% on
the median `Strings` decode, which changed sides between repeats.
Every encode used a cleared output buffer and an unchanged message.

This is the Rust subset of [SX's benchmark at `a120d8b`](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md).
SX, C++, upb and Go have no measurements on this host yet. The codec
comparison says nothing about transport throughput.

## Results with the SX lockfile

[Adapter `e2161de`](https://github.com/mingley/pure-protobuf/commit/e2161deb7775f1cfa379b50a0c1523becf8172d6) · [60 driver samples](locked-codec.jsonl) · [12 packed reads](locked-packed.jsonl)

The first ten rows use SX's operations. Each cell is the median of
three runs on CPU 0, pbrs first. A win means pbrs took less time in
that repeat. The last two rows add a read of each packed value and stay
outside the score. The generated Prost messages were identical to the
earlier builds. The executable SHA-256 with SX's workspace lock was
`0c31a81f4bab8fdfc6aaaea576bae134e5d1a5afac33ec345771d87ac4eab678`.

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 91.82 | prost | 84.94 | 0.93× | 0/3 |
| small | encode | 18.59 | prost | 28.82 | 1.55× | 3/3 |
| nested | decode | 731.40 | prost | 852.85 | 1.17× | 3/3 |
| nested | encode | 171.05 | prost | 391.61 | 2.29× | 3/3 |
| numbers | decode | 396.95 | prost | 3,381.05 | 8.52× | 3/3 |
| numbers | encode | 79.28 | prost | 4,606.07 | 58.10× | 3/3 |
| strings | decode | 5,434.11 | prost | 5,410.07 | 0.996× | 1/3 |
| strings | encode | 658.82 | prost | 839.73 | 1.27× | 3/3 |
| large | decode | 252,554.14 | prost | 331,370.85 | 1.31× | 3/3 |
| large | encode | 30,385.77 | prost | 91,490.58 | 3.01× | 3/3 |
| numbers | decode_packed | 3,112.98 | prost | 4,042.63 | 1.30× | 3/3 |
| large | decode_packed | 368,565.27 | prost | 306,285.71 | 0.83× | 0/3 |

## What changed when we read the values?

Both readers construct a fresh owned message. The pbrs generator enables
`owned_message_fields(true)`, so parsing constructs nested messages.
Validated packed data can still stay encoded. Repeated encoding can reuse
packed bytes or cached sizes on an unchanged message.

The `decode_packed` control sums all 1,024 numbers, including the bit
patterns of the doubles, or the counts in each of 1,000 records in
`Large`. pbrs led by 1.30× on the median for `Numbers`. It lost every
repeat on `Large` in all three comparisons. The next experiment is to profile
the first [packed slice read](../../../src/packed.rs), separating
allocation and decoding from the cost of visiting each record.
An improvement must preserve normalization and the cost of forwarding
messages without reading them.

## Standalone Prost with pbrs first

[Adapter `e2161de`](https://github.com/mingley/pure-protobuf/commit/e2161deb7775f1cfa379b50a0c1523becf8172d6) · [60 driver samples](reversed-codec.jsonl) · [12 packed reads](reversed-packed.jsonl)

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 89.19 | prost | 87.98 | 0.99× | 0/3 |
| small | encode | 15.24 | prost | 26.89 | 1.76× | 3/3 |
| nested | decode | 726.84 | prost | 1,081.75 | 1.49× | 3/3 |
| nested | encode | 174.78 | prost | 459.09 | 2.63× | 3/3 |
| numbers | decode | 366.69 | prost | 4,211.63 | 11.49× | 3/3 |
| numbers | encode | 75.37 | prost | 4,880.64 | 64.76× | 3/3 |
| strings | decode | 4,811.80 | prost | 5,957.80 | 1.24× | 3/3 |
| strings | encode | 624.67 | prost | 849.85 | 1.36× | 3/3 |
| large | decode | 265,668.08 | prost | 326,300.41 | 1.23× | 3/3 |
| large | encode | 30,933.09 | prost | 81,946.97 | 2.65× | 3/3 |
| numbers | decode_packed | 3,227.76 | prost | 4,187.05 | 1.30× | 2/3 |
| large | decode_packed | 395,301.42 | prost | 298,137.54 | 0.75× | 0/3 |

## Standalone Prost with Prost first

[Adapter `e438417`](https://github.com/mingley/pure-protobuf/commit/e4384174842e4912637bc677ec3544104d68349b) · [60 driver samples](codec.jsonl) · [12 packed reads](packed.jsonl)

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 79.27 | prost | 86.61 | 1.09× | 2/3 |
| small | encode | 15.68 | prost | 25.98 | 1.66× | 3/3 |
| nested | decode | 717.15 | prost | 817.54 | 1.14× | 3/3 |
| nested | encode | 168.61 | prost | 373.74 | 2.22× | 3/3 |
| numbers | decode | 397.60 | prost | 3,278.39 | 8.25× | 3/3 |
| numbers | encode | 78.23 | prost | 4,359.00 | 55.72× | 3/3 |
| strings | decode | 4,976.02 | prost | 5,431.97 | 1.09× | 2/3 |
| strings | encode | 576.81 | prost | 745.69 | 1.29× | 3/3 |
| large | decode | 271,386.32 | prost | 314,694.61 | 1.16× | 3/3 |
| large | encode | 31,837.80 | prost | 89,440.98 | 2.81× | 3/3 |
| numbers | decode_packed | 3,121.65 | prost | 3,983.34 | 1.28× | 3/3 |
| large | decode_packed | 360,313.55 | prost | 310,656.01 | 0.86× | 0/3 |

The second build added ordered, field-by-field checks before timing.
Both the binary and run order changed, so a reversal cannot be attributed
to order alone. Both builds compared every encoded byte with the input
and checked the packed sums. The second also matched lengths, order,
double bits and per-record counts against Prost and rejected truncation.
These are the two SHA-256 binary digests in execution order.

```text
63b8b03c16a58e7f218b3a970d894bc83cb7dc9bd750dff6d9db8e99c7259a12
a5148c0ba59ae425f4245ccc4d019dfd6c9e5d7cf680cc517a7b1022d38f145a
```

## Reproduce and interpret

Replay the rows without compiling anything.

```sh
d=docs/evidence/sx-codec
python3 -B bench/sx/report.py "$d/locked-codec.jsonl" --packed "$d/locked-packed.jsonl"
python3 -B bench/sx/report.py "$d/reversed-codec.jsonl" --packed "$d/reversed-packed.jsonl"
python3 -B bench/sx/report.py "$d/codec.jsonl" --packed "$d/packed.jsonl"
```

The driver uses one logical CPU (0) on a shared Linux AMD EPYC 9V74
with a four-CPU quota. No run recorded a throttled period. Each
operation calibrates to about 100 ms per batch, then takes the median
of 15 batches. Decode includes the drop. Encode starts with an already
parsed value and a vector with enough capacity. The warm-up fills
size caches. Measure first encode and mutation separately using the
[owned-output comparison](../readme-20261214/README.md).

The sandbox could read the pinned source pages but could not clone SX.
We reconstructed the [schema](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/proto/bench.proto),
[generator](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/codec/gen/main.go),
[Prost driver](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/codec/prost/src/main.rs)
and [run script](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/run-codec.sh)
from those pages. Go 1.27.4 with protobuf v1.36.12 regenerated all
five published lengths. Verify [these hashes](../../../bench/sx/fixtures.sha256)
against a direct checkout before external use. We could not independently
compare the upstream binary blobs.

Rust 1.100.0, protoc 35.1, release optimization level 3, fat LTO, one
codegen unit and abort on panic. The two earlier runs used SX's Prost driver
built as a standalone workspace member with the same dependency versions
as [the adapter](../../../bench/sx/Cargo.lock). Its executable SHA-256 was
`b9c1d3478df0fb041b4762be801597796da756da8f678182e90c2428426b995e`.
SX's workspace lock differs in some transitive build dependencies.
A separate build with that lock generated identical Prost message code
but a different binary. Use the [locked recipe](../../../bench/sx/README.md)
for new runs. The packed controls use the adapter's own Prost arm.
