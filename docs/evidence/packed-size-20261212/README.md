# How much does sizing a packed message cost?

**PK-14k · dev-loop · December 12, 2026.** On the generated
`TestAllTypesProto3.packed_fixed32` at
[`6092560`](https://github.com/mingley/pure-protobuf/commit/6092560dd1d8447cf87ff486e837b24909fdf843),
`serialized_len()` on a new 5 MB field allocated a 5 MB encoding.
The following write into a reusable buffer allocated nothing.
Skipping the explicit length check moved that allocation to the write.
Forwarding an unmodified parsed field avoided it.

[Check a size budget before building a batch](../../benchmarks.md#check-a-packed-batch-against-a-byte-limit).
The [public regression](https://github.com/mingley/pure-protobuf/commit/7682e730b669012720c578810ee7611c657afcbd)
covers a size query followed by a push across 16 KiB, a same-length edit
and repeated writes after a prefix. It permits a future allocation-free writer.

## Where the time goes

[Generated pbrs and Prost 0.14.4 callers](size.rs) build 1,250,000
`fixed32` values, query the length, then encode into a preallocated
buffer. These are median CPU microseconds per update under the default
allocator. Each timing includes clock overhead, which dominates the
shortest queries. Allocation requests come from separate builds.

| Stage | pbrs | Trial | Prost | Requested bytes, pbrs / trial / Prost |
| --- | ---: | ---: | ---: | ---: |
| Build from a range | 783.8 | 266.3 | 274.3 | 5,000,128 / 5,000,128 / 5,000,000 |
| `serialized_len()` or `encoded_len()` | 1,128.2 | 0.7 | 0.9 | 5,000,000 / 0 / 0 |
| First write after sizing | 194.6 | 155.5 | 800.4 | 0 / 0 / 0 |
| Second write | 163.7 | 156.8 | 826.1 | 0 / 0 / 0 |
| Build, size and write once | 2,100.4 | 422.5 | 1,078.3 | 10,000,128 / 5,000,128 / 5,000,000 |
| Build and write once without an explicit size check | 2,217.1 | 427.8 | 1,115.6 | 10,000,128 / 5,000,128 / 5,000,000 |

Counting only the first write after sizing makes pbrs appear over 4×
faster than Prost. Including preparation and sizing, pbrs took nearly
twice as long. The [sizer](../../../src/codegen/encode.rs) asks for
[packed bytes](../../../src/packed.rs), so it can populate the cache.
A parsed fixed-width field can use the original validated run. Editing it
requires decoded values and discards the saved encoding.

## One update and several writes

Each cell is **Prost CPU time divided by current / trial CPU time**.
Ratios above one favor pbrs. Each total includes building or parsing the
message, editing the last word if requested, one explicit size query
and the indicated number of writes. Reuse writes into a cleared buffer.
Owned returns a new vector each time. The same eight-write sequence
supplies all three prefixes, so these columns share samples.

| 5 MB input | Output | One write | Two writes | Eight writes |
| --- | --- | ---: | ---: | ---: |
| Build | Reuse | 0.517 / 2.581 | 0.847 / 3.280 | 2.170 / 4.691 |
| Build | Owned | 0.797 / 1.380 | 1.025 / 1.711 | 2.038 / 2.971 |
| Parse | Reuse | 4.645 / 4.683 | 4.779 / 4.833 | 5.185 / 5.106 |
| Parse | Owned | 1.498 / 1.491 | 1.816 / 1.811 | 3.087 / 3.029 |
| Parse and edit | Reuse | 0.985 / 1.081 | 1.250 / 1.313 | 2.245 / 2.366 |
| Parse and edit | Owned | 0.853 / 1.354 | 1.068 / 1.647 | 2.059 / 2.823 |

Both parsers receive the same borrowed bytes. Parse and edit changes
the final word to `u32::MAX` before sizing. The current runtime requested
5,000,120 bytes for parsing and 10,000,120 bytes for parsing plus editing.
In the edited case sizing then requested another 5 MB. Prost requested
16,777,200 bytes while parsing in both cases, including growth requests.
These counts measure cumulative requests, not peak or retained memory.

## Why keep the runtime unchanged?

The trial reapplies the [early absence check](../packed-empty-20261212/guard.patch)
and [borrowed little-endian encoding](../packed-direct-20261212/direct.patch)
from [PK-14d](../packed-empty-20261212/README.md#why-the-changes-stayed-out)
in a temporary export. It avoided the extra payload allocation on built
and edited messages. It also extends the public codec trait and changes
how the existing unsafe byte conversion is used. Those changes remain
experimental. The current library and generator are unchanged.

The table counts totals whose **median paired ratios** reached 3× on
both CPU and elapsed time. Each row has 18 totals across the three
inputs, two outputs and three write counts. The last column counts
trial CPU regressions above 2% against current pbrs.

| Allocator | Payload | Current at 3× | Trial at 3× | Trial losses |
| --- | --- | ---: | ---: | ---: |
| [Default](samples.json) | 16 KiB | 16 | 18 | 3 |
| Default | 5 MB | 4 | 6 | 2 |
| [Heap control](heap.json) | 16 KiB | 16 | 18 | 0 |
| Heap control | 5 MB | 14 | 18 | 3 |

Changing only the [glibc thresholds](../packed-fixed-20261212/README.md#why-check-the-allocator)
moved the fresh 5 MB one-write reuse ratio from 0.517 to 2.086 for
current pbrs and from 2.581 to 3.714 for the trial. All 24 allocation
records matched across allocator settings. Even preparation times
differed between builds despite identical request counts. The
identical-binary control gave median CPU ratios of 0.951 to 1.035
across the totals. This shared host cannot reliably resolve a 2% change
or establish its cause. The trial missed the acceptance limits.

## Measurement and replay

The [driver](report.py) rotates process order over eight rounds, reverses
the second cycle and shuffles cases. Both `base` and `control` invoke
the same pbrs binary. Prost runs in that executable too. Each process
discards a warm-up, then times 256 updates at 4,096 words or four at
1,250,000 words. The allocation build records one update after warm-up.
Preparation, size and each write have separate timers. Totals sum
durations before computing paired ratios. Buffer clearing, byte checks
and final drops are outside the timers. Every write must equal the
independent wire oracle. The checks can warm caches between writes.
These stage sums do not measure uninterrupted request latency or tails.

[Initial allocation check](baseline.json) rows are preparation, sizing,
first write, second write and six further writes combined. Each lists CPU
and elapsed nanoseconds, calls and requested bytes for one update.
The [base](base.svg) and [trial](trial.svg) Callgrind profiles include
setup, verification, warm-up and three updates of 4,096 words.

From the repository root, check saved reports offline and run the focused
consumer test.

```sh
d=docs/evidence/packed-size-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --test repeated_storage packed_size_before_edit
```

For new measurements, use a checkout containing `6092560`, the
[Linux prerequisites](../packed-empty-20261212/README.md#replay) and
`protoc` 35.1 on `PATH`. Choose an available CPU. The script creates
a new export, builds both variants, verifies wire bytes against both
peers and protoc, then captures default and heap samples.

```sh
work=$(mktemp -d)/size
taskset -c 2 bash "$d/replay.sh" "$work"
```

Locally, timing ran on CPU 2 of a shared AMD EPYC 9V74, Linux x86-64,
glibc 2.41, Rust 1.100.0 with thin LTO and one codegen unit, Python 3.12
and Valgrind 3.24. Both runtimes passed Google v35.1 required twice
and recommended once through Edition 2023. The storage tests passed
on Rust 1.100.0 and 1.85.0 for current pbrs and 1.100.0 for the trial.

## Next experiment

[PK-14l](../packed-loop-20261212/README.md#how-much-memory-did-a-send-use)
now measures complete updates, peak requested bytes and whole-process
minor faults. It records a large allocator effect on a fresh 5 MB message.
Isolated hosts and per-update fault attribution remain open.

Separate allocator effects from encoding. Use the same 5 MB build and
parse-and-edit inputs, capture minor faults and peak live bytes per
update, and time complete loops without intervening checks. Keep an
untimed byte oracle. Compare fresh buffers with steady reuse, including
unread forwarding. Require stable identical-binary controls on isolated
cores and the existing small-message gates before any runtime change.
