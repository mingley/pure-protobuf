# Why keep the current integer decoder?

**Both alternatives slowed a message with 80 occurrences of one integer field.** They
looked faster on individual messages and saved instructions in both
workloads. A benchmark of one message shape would have missed the loss.
PK-19g keeps the existing decoder and adds a [generated-message
test](../../../../tests/runtime.rs) for the boundary between adjacent
varint bytes.

These are local **dev-loop** results for native Rust generated bindings
at `ab8e90328d0eb94917cbb7e0f54b1aa5458f2f82`. The tests landed at
`25dd597ecae7fe418a07c713e3d9a18ab93d0fc7` with the same runtime.
Neither trial ships.

## How do the reads differ?

A varint stores seven payload bits in each byte. The high bit signals
another byte. Once the decoder reaches the third byte, it already knows
that both earlier bytes continue.

- [XOR](xor.patch) combines the entire bytes, then cancels the
  continuation bits together. [Four-byte profile](xor/trial.svg) ·
  [Original profile](xor/base.svg)
- [Window](window.patch) adds a length check. If ten bytes remain, one
  bounds check covers the longest possible integer. Shorter tails retain
  individual checks. [Four-byte profile](window/trial.svg)

The [mixed input](../widths.rs) contains 80 occurrences of one singular
`int64` field in a single message. It cycles through all ten widths
eight times, then shuffles the values. Both peers validate every value
and retain the last one. The single-message rows below each read a
single fixed ID. Each cell gives the short and long runs in that order.

| Trial | Read | Simulated instructions before → after | CPU change | Pairs faster |
| --- | --- | ---: | ---: | ---: |
| XOR | Four bytes | 123 → 119 | −2.3% / −1.5% | 9 / 12 of 16 |
| XOR | Mixed | 6,992 → 6,408 | +11.3% / +9.5% | 1 / 0 of 16 |
| Window | Four bytes | 123 → 122 | +8.2% / +6.9% | 3 / 2 of 16 |
| Window | Ten bytes | 182 → 151 | −7.8% / −7.0% | 13 / 16 of 16 |
| Window | Mixed | 6,992 → 5,974 | +11.7% / +10.2% | 0 / 0 of 16 |

CPU change is the median paired trial time divided by baseline time,
minus one. Positive means slower. The mixed reads allocated zero times.
Their p50 / p99 latencies also rose, in nanoseconds.

| Trial | Short before → after | Long before → after |
| --- | --- | --- |
| XOR | 351 / 361 → 381 / 391 | 351 / 380 → 390 / 401 |
| Window | 351 / 361 → 390 / 391 | 351 / 371 → 390 / 391 |

The target was at least 2% fewer instructions on the mixed input and
widths four through ten. XOR cleared it. Window missed at four bytes.
The stock comparator found no primary counter regression over 1%
for [XOR](xor/devloop.txt) or [Window](window/devloop.txt).
We held both because the mixed workload used more CPU in 63 of 64 pairs.

## Where does pbrs stand?

Using the faster of the two Prost 0.14.4 links in each block, the
baseline achieved **1.11–1.12×** Prost speed by CPU on the mixed
message, and **0.87–0.88×** on a four-byte ID encoded into a reused
buffer and immediately merged. Both are below the 3× target. The
`typed` controls use a valid source and avoid byte validation. Exclude
them from matching wire comparisons.

The [second driver](../../merge-input-20261213/copy/README.md) rotates
100 individual generated IDs. The caller reuses the destination, but
each merge sees a single field. These pbrs-only CPU ratios divide
baseline by trial time. Higher than one favors the trial. The ranges
cover two CPUs, three seeds and two link layouts.

| Source | XOR | Window |
| --- | ---: | ---: |
| Existing bytes | 1.053–1.069× | 1.032–1.056× |
| Freshly encoded bytes | 1.006–1.028× | 1.004–1.036× |
| Freshly copied bytes | 1.021–1.131× | 1.032–1.077× |

**Next test.** Keep one fixed byte sequence and vary how many calls
consume it. Split only at field boundaries, preserving order and the
destination. Compare 1, 2, 4, 8, 16 and 80 fields per call. Verify the
state at each split, including a truncated last field. This separates
work per call from work per field without changing the values or order.

## Reproduce

Run from the repository root. Replay the pinned results with Python 3.
The report includes all widths, CPU, elapsed time, p50/p99, allocations
and instructions. The archived latency samples are sorted within each
block to compress them. Replaying gives identical percentiles. Sample
order within a latency block is unavailable.

```sh
bash docs/evidence/varint-merge-20261213/continuations/replay.sh
cargo test --locked -p pbrs --test runtime scalar_varint_merge
PBRS_VARINT_BULK_N=250000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
```

The [peer check](peers.sh) needs Python `protobuf==7.35.1` using upb.
It checks wire decoding of `Timestamp.seconds` and the immediately
following `nanos` field, including padded encodings and bit 63.
Some values fall outside the valid calendar range. This checks wire
decoding only. All 1,020 cases agreed across pbrs, Prost 0.14.4 and
Google Python upb 7.35.1. The [conformance report](conformance.json)
covers the retained code at `25dd597` through Edition 2023.

```sh
here=docs/evidence/varint-merge-20261213/continuations
work=$(mktemp -d)
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
bash "$here/peers.sh" "$work/peers"
for trial in xor window; do
    python3 -B "$here/export.py" "$trial" "$work/$trial"
    cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
        compare --baseline "$work/$trial/base.json" --current "$work/$trial/trial.json"
done
```

For a fresh Linux capture use the [same tools as the input study](../../merge-input-20261213/README.md#reproduce)
plus GNU patch. Use a full checkout and select a second allowed CPU.
The patches reconstruct the local trials from the pinned source.
The script checks their Git blob hashes before building. The archived
run used CPU 4 and CPU 2 on a shared AMD EPYC 9V74. Neither width run
recorded throttling. The [paired measurements](../check.py) use 16
blocks per CPU and collect 16,384 latency samples per case per CPU.
The [shuffled driver](fresh.py) alternates revision order within paired
blocks and records CPU and elapsed time.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/varint-merge-20261213/continuations/replay.sh xor "$work/xor"
REPEAT_CPU=2 bash docs/evidence/varint-merge-20261213/continuations/replay.sh window "$work/window"
```
