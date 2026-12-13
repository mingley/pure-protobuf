# How many calls should a byte merge take?

**Use one call if you already have one complete message in a slice.**
Splitting a 520-byte message into 80 one-field merges used 52–56%
more pbrs CPU. Finding field boundaries and copying bytes would add
work outside this measurement. It says nothing about the cost of
joining separate buffers. Preserve application and RPC boundaries.

PK-19h is a local **dev-loop** comparison of generated bindings at
`4a1bb821a4780b491e5f95dcff39a1334ff842fd` against Prost 0.14.4.
The [driver](splits.rs) borrows the same [80 shuffled occurrences](../widths.rs)
of a singular `int64` field from one allocation. It splits only between
fields, validates every occurrence and reuses one destination. Both
implementations retain the last value. This tests neither packed arrays
nor network fragmentation.

## How fast is a complete update?

Each row consumes all 520 bytes in order. CPU times are nanoseconds
per update in the baseline executable. The first ratio divides Prost
CPU by pbrs CPU in that executable. The last column uses the faster
of the two Prost readings in each paired block to check the effect of
relinking. Higher favors pbrs. **None reached 3×.**

| Fields per call | Calls | pbrs CPU | Prost CPU | Prost / pbrs | Faster Prost / pbrs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 80 | 513–523 | 595–630 | 1.15–1.20× | 1.11–1.20× |
| 2 | 40 | 426–443 | 526–568 | 1.24–1.28× | 1.23–1.28× |
| 4 | 20 | 377–391 | 498–539 | 1.31–1.36× | 1.30–1.36× |
| 8 | 10 | 352–365 | 461–509 | 1.29–1.39× | 1.29–1.39× |
| 16 | 5 | 340–345 | 431–496 | 1.27–1.43× | 1.26–1.43× |
| 80 | 1 | 332–341 | 393–466 | 1.18–1.38× | 1.18–1.38× |

All measured loops made zero allocation requests. Ranges span four
medians, one per CPU and link layout. Ratios use paired samples.
The [report](report.py) includes elapsed times and individual
latencies at p50 and p99, including the 20 / 31 ns empty timer.

**Tail latency was mixed.** At one field per call pbrs p50 was
511 ns against 571–591 ns for Prost. On CPU 2 in the normal link,
pbrs p99 lost at one, two and four fields per call, respectively
1,051 vs 701 ns, 871 vs 571 ns and 721 vs 591 ns. These were the three
losses among 24 same-build p99 comparisons. On that CPU the shuffled
link gave 551 vs 651 ns for one field per call. Treat the tails as
observations on a shared host.

## Why did the previous trial lose?

[PK-19g](../continuations/README.md) saw faster individual IDs and
slower mixed messages after [combining continuation bits](../continuations/xor.patch).
**The number of calls alone cannot explain that reversal.** With this
fixed sequence the trial used more CPU in 376 of 384 pbrs pairs,
including all 64 pairs with one field per call. Even the unchanged
Prost control moved between −3.3% and +16.4% after relinking. Keep
the trial out of the runtime. The size of its CPU effect is uncertain.

| Calls | Baseline simulated instructions | Trial | Trial CPU change |
| ---: | ---: | ---: | ---: |
| 80 | [10,321](normal/base-1.svg) | [9,737](normal/trial-1.svg) | +15–17% |
| 1 | [7,003](normal/base-80.svg) | [6,419](normal/trial-80.svg) | +18–19% |

The baseline adds 42 simulated instructions per extra call, including
the caller loop. The slow varint reader accounts for 39% of instructions
with 80 calls and 58% with one call. **Next test** the cost of entering
[generated merge code](../../../../src/codegen/parse.rs). Try moving
unknown-field capture and insertion together out of the common path.
Measure both known and unknown fields, wrong wire types, empty input,
error recovery, binary size and complete-message CPU before adopting it.

## What survives an error?

[The Rust check](splits.rs) and [Google Python check](peers.py)
independently generate the same bytes and verify the same SHA-256.
Google's `Int64Value` has the same wire shape as the generated `Id`.
For each group size we checked the decoded value and encoded bytes
after each complete call. The Rust check also checks cached size.
Then we kept the last tag and tried every incomplete final varint.

All four readers agreed on 156 complete calls, rejected 860 truncated
calls and recovered on retrying the final field. **State immediately
after rejection varied.** In 815 cases pbrs, Prost and Google pure
Python kept the previous complete value while Google upb exposed the
low bits of the partial varint. In 45 cases the two values coincided.
This is an observation about the pinned backends. A caller needing
all-or-nothing behavior can [apply the update to a clone](../../../guides/performance.md#keep-the-original-on-a-failed-merge).

## Reproduce

From the repository root, replay the archived samples with Python 3.
The optional independent check needs `protobuf==7.35.1`.

```sh
here="$PWD/docs/evidence/varint-merge-20261213/splits"
bash "$here/replay.sh"
PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=python python3 -B "$here/peers.py"
PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=upb python3 -B "$here/peers.py"
```

For a fresh Linux run use a full checkout, GNU patch and the
[tools for the input study](../../merge-input-20261213/README.md#reproduce).
Select a second allowed CPU other than the highest one. The [build](build.sh)
checks the 520-byte input hash and split behavior in every binary before
timing. It applies XOR only in scratch and verifies the resulting blob.

```sh
here="$PWD/docs/evidence/varint-merge-20261213/splits"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
cd "$work"
bash "$here/build.sh"
REPEAT_CPU=2 bash "$here/replay.sh" --capture
(cd normal && bash "$here/profile.sh")
```

We used Rust 1.100.0, protoc 35.1, Python 3.12 and Valgrind 3.24
on a shared AMD EPYC 9V74. Each layout ran 16 paired blocks of
15,000 updates on CPU 4 and 60,000 on CPU 2. The [normal](normal/short.json)
and [shuffled](shuffled/short.json) links have separate binaries for
timing and allocations. The [paired driver](../../packed-construction-20261211/measure.py)
alternates peer and revision order. Neither CPU window recorded
throttling. The short run also counts instructions by subtracting
500 updates from 1,000 and dividing by 500. [Latency](../../packed-nine-20261213/tails.py)
uses 16,384 samples per case per run. Samples are sorted within each
block for compression, preserving ranks and discarding observation order.
