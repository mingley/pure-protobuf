# Reading consecutive bytes and strings from Google-generated Rust messages

**UK-07j · local comparison · December 16, 2026.** Parsing and dropping
32 eight-byte values took **28–29% less CPU** than in the stock Rust
kernel (1.40–1.41×). C upb still led every repeated byte and string
case. The kernel uses the same allocations and storage as before.

[Baseline `d4465f7`](https://github.com/mingley/pure-protobuf/commit/d4465f741da3aa18d80d0d60659437424d550126) · [Decoder `77dfd2d`](https://github.com/mingley/pure-protobuf/commit/77dfd2d13cd88311bfc36c184c36307c307a539b) · [Earlier storage experiment](../kernel-byte-headers/README.md)

[Google-generated and native conformance](conformance.md) separates
the 6,540 response categories from the cases that actually passed.

## Fresh parse and drop

The [Rust caller](../kernel-packed-decode/read.rs) parses a generated
`Batch`. The [C upb 35.1 caller](../kernel-packed-decode/read.c) uses
the matching MiniTable. Both check required fields, expose the message
to an optimization barrier, and drop the message and arena. Calls do
not time serialization, getters or clone. The Rust call uses the
Google-generated kernel, independent of native Rust bindings and gRPC.

The first three numeric columns report median process CPU ns per call in the
[23-case run](bytes/timing.jsonl). Ratios compare members of the same
process block. The two figures are medians in the full run and the
[10-case repeat](bytes/focus/timing.jsonl). Values over 1 favor the
candidate. Each case includes all 24 orders of two stock Rust processes,
the candidate and C upb. [Reports](../kernel-byte-headers/bytes_timing.py)
include wall time percentiles for batches divided by batch length.

| Repeated input | Stock Rust | Candidate | C upb | Stock / candidate | C / candidate |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 × 8 B | 162 | 164 | 56 | 1.020× / 1.010× | 0.350× / 0.351× |
| 2 × 8 B | 209 | 186 | 73 | 1.110× / 1.106× | 0.394× / 0.391× |
| 8 × 8 B | 568 | 451 | 185 | 1.276× / 1.296× | 0.425× / 0.423× |
| 32 × 8 B | 1,884 | 1,334 | 590 | 1.407× / 1.395× | 0.450× / 0.445× |
| 256 × 8 B | 19,828 | 15,891 | 4,052 | 1.234× / 1.190× | 0.254× / 0.254× |
| 1,024 × 8 B | 78,990 | 63,205 | 16,462 | 1.243× / 1.256× | 0.259× / 0.259× |
| 8 × 12 B strings | 637 | 510 | 234 | 1.235× / 1.228× | 0.465× / 0.473× |
| 8 byte arrays and 8 strings | 1,118 | 859 | 407 | 1.280× / 1.294× | 0.463× / 0.458× |

All 21 affected cases improved by the paired CPU measure in the full
run. Each repeat also improved. At 256 values the Rust process used
less CPU than stock in 45 of 48 blocks and still took about four times
the CPU of C upb. No byte or string case reached the 2× target.
Treat single-value differences as unresolved. Medians of separate
process times can move in the opposite direction to paired ratios,
as in the first row.

## What the comparison isolates

The parser can resolve the array and UTF-8 policy once across successive
occurrences of the same one-byte tag. It validates each length and
payload before appending a value. A different byte or multi-byte field
number returns control to the usual decoder. Repeated messages and
groups still recurse before borrowing their destination array.

For 256 eight-byte values, Callgrind instructions fell from
[272,715](base.svg) to [228,596](fast.svg) per message. The parse
still made 532 allocation requests for 20,747 B. The [stock](bytes/base.heap)
and [candidate](bytes/fast.heap) rows cover 37 cases including clone,
clear and drop. The [fusion controls](donor/fast.heap) transfer
independently parsed children to one parent. All 36 match their
[stock counterparts](donor/base.heap) for requests, requested and
live bytes, and glibc usable bytes. See [the meter](../kernel-byte-headers/heap.rs)
for the distinction between cumulative and live bytes.

The [generated getter probe](tags/main.rs) checks mixed packed and
unpacked numbers, unknown fields, nonminimal tags, the one-byte
boundary at field 15, and a switch from field 33 to field 1. Their
numeric tags share a low byte. The getter still returns all
complete strings after a malformed tail. The probe checks lengths,
UTF-8, getters, clone and serialization. The C peer verifies the 109
canonical inputs. Rust checks the mixed and malformed probe separately.

## Why the loop is separate

The [first version](inline/decoder.patch) put the loop directly in
the field decoder. The unrelated 256-element mixed numeric case
measured [0.994×](inline/ordinary/timing.jsonl),
[0.977×](inline/ordinary/focus/timing.jsonl) and
[0.983×](inline/ordinary/controls/timing.jsonl) against stock Rust.
Its [byte measurements](inline/bytes/timing.jsonl) are separate.

With the helper, that same control measured
[1.019×](ordinary/timing.jsonl), [1.035×](ordinary/focus/timing.jsonl)
and [1.025×](ordinary/controls/timing.jsonl). The cause of the earlier
slowdown is unresolved. Several unrelated results still varied.
For 256 fixed32 values, the first two comparisons gave 0.977× and 0.964×.
A [longer check](ordinary/additional/timing.jsonl) gave 0.995×.
For 256 fixed64 values the three numbers were 1.007×, 0.977× and
0.988×. No helper control below 0.985× in either initial run remained
below it with four times as many calls per batch. This check used
the [same controls as the first version](controls.py), plus
[other cases below 0.985×](additional.py). The raw results retain
the small losses.

## Replay

Run from the repository root with the [pinned toolchain](../kernel-packed-decode/README.md#reproduce)
and C upb archive. The measurements used CPU 3 on a shared Linux x86-64
AMD EPYC 9V74 host with glibc 2.41. Cgroup throttle counts
were unchanged through each capture. The replay takes the decoder
from the candidate revision and runs it with the stock source tree.

```sh
d=docs/evidence/kernel-byte-runs
python3 -B "$d/check.py"
python3 -B docs/evidence/kernel-byte-headers/bytes_timing.py "$d/bytes"
python3 -B docs/evidence/kernel-packed-decode/timing.py "$d/ordinary"
python3 -B "$d/controls.py" ordinary "$d/ordinary/controls"
bash "$d/replay.sh" --check
```

The [script](replay.sh) stages the sources in a temporary directory.
Use `--prepare` for the sources, descriptors and fixtures alone.
Set `CPU` to an available quiet core and omit `--check` to repeat timings.
Set `INLINE=1` to replay the first version.
