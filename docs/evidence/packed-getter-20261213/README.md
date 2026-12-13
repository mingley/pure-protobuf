# Can a bigger first allocation speed up short packed reads?

**PK-04y · dev-loop.** Keep the existing decoder. Reserving eight slots
saved one allocation on the [57-byte example](../packed-handles-20261213/README.md)
and improved its shared read in all 32 CPU pairs. Six other full reads
slowed by over 1% on both CPUs.

## Try the same IDs in opposite orders

This command reads saved allocation counts. Choose a payload length
from 40 to 81 bytes. No Rust build is needed.

```sh
python3 -B docs/evidence/packed-getter-20261213/sweep.py 48
```

At 48 bytes, the list contains eight copies of `7` (one byte each) and
four copies of `-1` (ten bytes each). The tag and length take two more
bytes. The order changes the decoder's first request for storage.

* **Short IDs first.** Baseline and trial each requested 360 bytes in
  four calls. The trial lost 31 of 32 CPU pairs. The baseline took 122
  and 124 ns per read on CPUs 4 and 2. The trial took 125 and 132 ns.
* **Wide IDs first.** The baseline requested 392 bytes in five calls.
  The trial requested 360 in four and won 30 of 32 pairs. CPU time went
  from 137 and 135 ns to 117 and 120 ns. Prost requested 224 bytes in
  three calls in either order.

Test both orders on representative inputs. Keep the order your application
needs when encoding repeated fields.

## What changed in the experiment?

A valid varint takes at most ten bytes. A 41-byte packed payload must
contain at least five values. When the vector starts with four slots,
it has to grow. The [trial](trial.patch) reserved eight slots on the
first lazy read of a validated 41–80 byte run if a continuation bit
appeared among the first four bytes. This avoids reserving eight just
before a bulk write of sixteen one-byte IDs.

The check was inside the getter's one-time initializer. It applied to
eight-byte elements whose codec opts into canonical varint reuse. This
includes `VarintI64` and could include a custom codec. The patch left
validation, immediate merges and direct edits of unread fields alone.
The [previous medium-list tests](../packed-reserve-20261211/README.md)
covered reservation in the shared bulk decoder.

The [allocation sweep](allocations.json) covers 42 lengths, two orders
and two operations. Each input uses as many ten-byte values as fit, then
fills the remaining bytes with one-byte values. The trial saved one
32-byte request in 112 of 168 rows and left 56 unchanged. When every
value is ten bytes, both orders coincide. Counts include reallocations.
They measure cumulative requests on this allocator.

## Full reads against Prost

The baseline is [`b5a7777`](https://github.com/mingley/pure-protobuf/commit/b5a7777fbac053eec45122f280cc9245bea07346).
Both libraries parsed a fresh owned message, summed the signed 64-bit IDs
with wrapping arithmetic and dropped the message. `append` adds 99 after
the read. The shared cases clone a pre-shared `Bytes` once per operation
on each side. The other ID cases use the same borrowed slice.

The first three columns of results show requests / bytes per operation.
Ratios show CPUs 4 / 2. Each is a median over 16 paired blocks. Above
one favors the trial. Each block uses the faster linked Prost 0.14.4
control. `front` puts short values first, `rear` puts them last. Their
suffix counts payload bytes. Other suffixes here count IDs.

| Case | Baseline | Trial | Prost | Baseline / trial CPU | Prost / trial CPU |
| --- | --- | --- | --- | --- | --- |
| `slicesingle16` | 5 / 408 | 4 / 376 | 3 / 224 | 1.080 / 1.078 | 0.882 / 0.884 |
| `sharesingle16` | 4 / 328 | 3 / 296 | 3 / 224 | 1.070 / 1.088 | 0.704 / 0.709 |
| `readreverse16` | 5 / 408 | 4 / 376 | 3 / 224 | 1.041 / 0.963 | 0.848 / 0.797 |
| `appendblend16` | 6 / 664 | 5 / 632 | 4 / 480 | 1.094 / 1.090 | 0.852 / 0.840 |
| `readfront41` | 4 / 264 | 3 / 232 | 2 / 96 | 1.231 / 1.246 | 0.779 / 0.790 |
| `readfront48` | 4 / 360 | 4 / 360 | 3 / 224 | 0.969 / 0.939 | 0.819 / 0.789 |
| `readrear48` | 5 / 392 | 4 / 360 | 3 / 224 | 1.166 / 1.158 | 0.949 / 0.935 |
| `readrear81` | 5 / 432 | 5 / 432 | 3 / 224 | 0.987 / 0.956 | 0.769 / 0.749 |
| `readones256` | 6 / 4,216 | 6 / 4,216 | 7 / 4,064 | 0.985 / 0.985 | 4.120 / 4.093 |
| `readpairs256` | 5 / 4,216 | 5 / 4,216 | 7 / 4,064 | 1.006 / 0.999 | 4.590 / 4.599 |
| `readnegative256` | 4 / 5,752 | 4 / 5,752 | 7 / 4,064 | 0.977 / 0.987 | 1.251 / 1.273 |

Both builds reached **3× on 2/41 full reads** on CPU and elapsed time in
both captures. These were 256 one-byte IDs and 256 two-byte IDs. The
baseline lost 27/41, the trial 26/41. The seven read-and-append cases
all lost in both builds. Three parse-only and cached controls are separate.
The 41 cases include the [earlier shared and slice matrix](../packed-share-20261213/README.md).

The [shared 16-ID baseline](profiles/sharesingle16/base-1000.svg) used
2,725 simulated instructions per read. The [trial](profiles/sharesingle16/trial-1000.svg)
used 2,502. At 41 bytes with the short ID first, the count fell from
[1,884](profiles/readfront41/base-1000.svg) to [1,507](profiles/readfront41/trial-1000.svg).
With 48 one-byte IDs it rose from [2,038](profiles/readones48/base-1000.svg)
to [2,049](profiles/readones48/trial-1000.svg).

The trial missed the [regression limit](../../plan/world-class/README.md#scoreboard)
on `readfront40`, `readfront48`, `readfront49`, `readrear81`, `readones256`
and `readnegative256`. Each slowed by over 1% twice on at least one
clock. The initial split-read loss on `slicesplit256` did not repeat.
Unchanged Prost controls moved by over 2% in 20 and 21 of the 41 cases.
That limits attribution. For `readfront48`, however, the Prost change
was under 0.4% on either CPU.

## Individual latency

Elapsed p50 / p99 in ns, nearest rank over 16,384 warm operations per
cell. Each includes 20 / 31 ns of measured clock overhead. The shared
p99 moved in opposite directions across captures. Only these four
16-ID cases have individual timings.

| CPU | Operation | pbrs | Trial | Prost in baseline | Prost in trial |
| --- | --- | --- | --- | --- | --- |
| 4 | `slicesingle16` | 160 / 270 | 150 / 200 | 130 / 160 | 130 / 160 |
| 4 | `sharesingle16` | 191 / 241 | 181 / 260 | 130 / 200 | 130 / 150 |
| 4 | `readreverse16` | 160 / 230 | 150 / 190 | 131 / 231 | 130 / 150 |
| 4 | `appendblend16` | 200 / 281 | 190 / 211 | 160 / 181 | 160 / 191 |
| 2 | `slicesingle16` | 160 / 200 | 150 / 180 | 130 / 160 | 130 / 231 |
| 2 | `sharesingle16` | 191 / 240 | 181 / 230 | 130 / 160 | 130 / 141 |
| 2 | `readreverse16` | 160 / 190 | 150 / 181 | 130 / 160 | 130 / 150 |
| 2 | `appendblend16` | 200 / 240 | 180 / 211 | 160 / 190 | 160 / 190 |

## Verify and reproduce

The [generated storage test](../../../tests/repeated_storage.rs) at
[`7c14e83`](https://github.com/mingley/pure-protobuf/commit/7c14e8341f4f4cbae41835cb12ffb0097a3e399c)
counts the first read and two pushes at 40, 41, 80 and 81 bytes, then
serializes and reparses. Both source trees passed 303 focused tests
and Clippy in separate Cargo target directories. No runtime change or
new conformance qualification resulted from this experiment.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_first_read_and_two_edits_limit_growth
bash docs/evidence/packed-getter-20261213/replay.sh
```

To collect new data, keep `79fc7ff` and `b5a7777` locally and choose an
allowed second CPU other than the highest. We used shared Linux on
AMD EPYC 9V74, Rust 1.100.0, Python 3.12, protoc 35.1, GNU patch and
Valgrind 3.24.0. The [build](build.sh) checks the [fixture hash](sources.sha256)
and uses thin LTO with one codegen unit. The [consumer](getter.rs)
checks fields, encoding after an edit and malformed input before timing.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-getter-20261213/replay.sh "$work/run"
```

The [report](report.py) checks [batch data](paired.csv.gz), [individual
samples](paired-tails.json.gz) and [binary hashes](paired.json). The
[second CPU](long.json) used [four times as many operations per
batch](long.csv.gz) and [new latency samples](long-tails.json.gz).
Both captures recorded zero cgroup throttling during batch measurement.
The separate allocation binaries used 1,000 operations for each length
and 2,000 in each timed case's allocation check. Callgrind totals
subtract fixed overhead using 500 and 1,000 iterations.

**Next experiment.** Isolate `readfront48` and `readrear48` in a single
executable. Check whether reusing the first continuation mask in
[`bulk_decode_varints`](../../../src/wire.rs) can avoid an extra prefix
test without slowing the dense and 81-byte controls. Keep both orders,
the 256-ID single-byte case and the read followed by a push as early
rejection tests.
