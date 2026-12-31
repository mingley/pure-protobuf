# Experiments that stay disabled

These changes were built and measured, and are not in any release or enabled
on main. They helped one case and hurt another, or the result did not repeat.
The code and data stay linked so nobody has to try them twice.

**On this page:** [Packed integer decoders](#packed-integer-decoders) · [Google kernel](#google-kernel) · [gRPC](#grpc)

**Base** and **Before** are the build without the change, **Repeat** is a
second run of that same build, and **Trial** is the change. **C upb**, or
**C**, is Google's C implementation built with FASTTABLE, its optional fast
parser.

## Packed integer decoders

A [later decoder](protobuf.md#packed-integers) replaced all six:

- [Wide masks](../evidence/upload-20261219/packed/window.patch)
- [Shared masks](../evidence/scheduling-20261219/packed)
- [Direct views](../evidence/scheduling-20261219/packed/view)
- [Reserved space](../evidence/scheduling-20261219/packed/reserved/)
- [Value starts](../evidence/scheduling-20261219/packed/starts/)
- [One mask per read](../evidence/scheduling-20261219/packed/first/)

## Google kernel

### Clones after edits

A [separate clone study](../evidence/kernel-short-owners/) changed
half of 1,024 distinct short values. Counting edited headers before
copying cut clone time on glibc from 28.73 to 6.65 µs, with FASTTABLE
at 7.35 µs. The same patch lost all eight blocks against the baseline
after just one edit on both glibc and jemalloc. It stays disabled.

The [allocator replay](../evidence/kernel-short-owners/allocator/) still
found 1,552 allocations or resizes in that half-edited lifetime against
20 for upb. A different [disabled trial](../evidence/kernel-short-owners/sparse/owned/)
keeps two short replacements inline. Median CPU ns on glibc for 1,024
distinct eight-byte values follow. C uses the pinned FASTTABLE decoder.

| Operation | Base | Repeat | Trial | C |
|---|---:|---:|---:|---:|
| Clone after one edit | 1,443.7 | 1,396.1 | 132.9 | 7,564.9 |
| Parse and replace every other value | 43,865.2 | 44,262.6 | 46,551.6 | 8,524.6 |
| Clone after replacing every value | 4,539.1 | 4,570.6 | 5,295.2 | 7,447.1 |

The two-edit peak fell from 44,032 to 11,024 requested bytes. After
three edits the separate [boundary controls](../evidence/kernel-short-owners/sparse/owned/controls/tables.md)
showed just 4/8 wins against both Rust controls on glibc and 5/8 on
jemalloc for parse and edit. C won all 208 parse-and-edit comparisons
in the original matrix.

### Reading a field after parsing

The [short field trials](../evidence/kernel-short-owners/lookup/) remain
disabled. In a 12-block dev-loop, retaining the index of the only field
reduced the tiny request from 50.58 to 36.39 CPU ns. Optimized C upb
took 39.89 and FASTTABLE took 40.79. The tiny response still took
62.75 against 54.75 and 58.12 ns. GoogleMessage1 proto2 typical reads
and GoogleMessage2 tiny clone-and-read slowed against both Rust controls.
All 40 cases and allocation counts are in the linked tables.

A [scalar-only trial](../evidence/kernel-short-owners/scalar/) reproduced
the tiny request improvement, from 49.61 to 36.33 ns. Both typical
GoogleMessage1 parses slowed against each identical control. The tiny
response still lost to both C builds. This patch stays disabled.

### Repeated byte edits

Two disabled storage trials used the same 1,024 distinct eight-byte
values. Median CPU ns on glibc follow. Compare each trial with its own
two baseline runs and C upb 35.1 FASTTABLE. The clone loop repeatedly
copies a prepared source. Page sharing has already frozen that source.

| Trial | Operation | Base | Repeat | Trial | C upb |
|---|---|---:|---:|---:|---:|
| [Promotion](../evidence/kernel-short-owners/sparse/promotion/) | Clone after every value changed | 4,437 | 4,464 | 4,489 | 7,540 |
| [Pages](../evidence/kernel-short-owners/sparse/pages/) | Parse and replace every other value | 43,141 | 43,251 | 26,576 | 8,512 |
| Pages | Clone after replacing every other value | 29,008 | 28,813 | 147 | 7,413 |
| Pages | Clone after every value changed | 4,239 | 4,145 | 146 | 7,301 |

Promotion recovered the cost of cloning a fully edited array but slowed
the third edit. Pages cut the half-edited clone from 1,036 allocation
requests to two. After clearing a fully edited array they held 31,976
bytes until drop, up from 17,032. C won all 208 parse-and-edit pairs
in each primary comparison. Both trials also lost on small inputs.

## gRPC

### Stream admission order

Earlier attempts kept the slot open to any caller and stay disabled:
[ordered wakeups](../evidence/scheduling-20261219/readers/ordered/),
[wider probes](../evidence/scheduling-20261219/readers/probes/) and
[waiting for a competing request](../evidence/scheduling-20261219/readers/challenge/).
The [previous comparison](../evidence/scheduling-20261219/readers/peer/cases.md)
ran on another host.

### HTTP/2 DATA fragmentation

**Still disabled.** A [fixed client](../evidence/scheduling-20261219/README.md#reassembly-with-a-fixed-client)
received 302 MB per run across 36 calls with 64 × 128 KiB replies.
Waiting to fit an entire write reduced median reassembly from 137.8 to
1.7 MB for zero-filled payloads and from 93.5 to 1.8 MB with noise.
Tonic used 1.0 and 1.6 MB respectively. These server revisions also
differ in other code. The [original comparison](../evidence/recovered-comparison-20261219/copy-128k.csv)
isolated the write change. Its [longer controls](../evidence/recovered-comparison-20261219/edge-fixed.csv)
lost throughput with both fixed clients. The writer still sends a prefix
when the full message cannot fit. See the [full earlier study](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#http2-data-fragmentation)
for the original patch, TLS, compression and alternate sizes.

[Rejoining an untouched prefix](../evidence/scheduling-20261219/intact/repeat/)
preserves progress under partial credit. On 0d0fa722 it cut reassembly
from 136.1 to 29.4 MB for zeros and from 130.6 to 19.9 MB for verified
noise. The four 128 KiB throughput ratios ranged from 0.957× to 0.982×
against stock. Smaller replies improved only with the native client.

### Reusing a receive buffer

An [isolated decoder trial](../evidence/scheduling-20261219/rollover/)
avoided growth in six of 14 cases by copying the incomplete prefix.
It stays disabled. Median end-to-end p99 in ms across six fixed-peer
blocks follows. Each RPC exchanges 32 messages. The varied endpoint
runs native before, native with the trial or Tonic, always with Prost.
The other endpoint uses Tonic. Each Tonic control is an independent run.

| Endpoint | Mode | Protobuf bytes | Before | Trial | Tonic | Missed offers before / trial / Tonic |
|---|---|---:|---:|---:|---:|---:|
| Server | Pipeline | 53 | 2.721 | 2.214 | 2.199 | 16 / 0 / 0 |
| Server | Pipeline | 54 | 4.393 | 3.692 | 2.138 | 0 / 15 / 0 |
| Server | Pipeline | 55 | 2.597 | 2.178 | 2.454 | 19 / 0 / 29 |
| Client | Pipeline | 53 | 2.409 | 2.203 | 2.685 | 0 / 0 / 0 |
| Client | Pipeline | 54 | 2.365 | 1.943 | 6.880 | 13 / 5 / 5 |
| Client | Pipeline | 55 | 11.187 | 2.091 | 5.047 | 51 / 0 / 27 |
| Server | Ping-pong | 54 | 4.839 | 6.373 | 6.720 | 0 / 0 / 0 |
| Client | Ping-pong | 54 | 10.486 | 11.165 | 9.360 | 0 / 0 / 0 |

Each arm received 24,000 offers per pipeline row and 6,000 per ping-pong
row. Losses before dispatch and large outliers limit comparisons. The
[full table](../evidence/scheduling-20261219/rollover/peer.md) includes
p50, worst p99, lag, CPU, memory, paired wins and passes under a 20 ms limit.

### Scheduled load generators

These runs send calls at a fixed rate. See the
[results they were meant to improve](grpc.md#scheduled-calls).

A separate [Linux timerfd experiment](../evidence/upload-20261219/timer)
reduced rejected offers from 852 to 24 per 156,000 ordinary RPCs.
The best complete run still had median dispatch lag equal to 19.5%
of median completion time. Across 25 complete pairs, median client CPU
increased 96% and end-to-end p99 rose in ten. The patch stays disabled.

[Independent dispatch](../evidence/scheduling-20261219/pacing) put the
clock, admission and first poll on another thread sharing the client CPUs.
It eliminated all 52 missed starts in the ready-task control. On actual
RPCs the missed offers rose from 1,006 to 1,125 per 156,000. Native client
to Tonic server at 6,500/s went from 27 to 537. Even the best complete
candidate run spent 13.9% of median completion time in scheduling lag.
Client CPU rose 46% across 15 complete pairs. This trial also stays disabled.

[Pinning the dispatcher](../evidence/scheduling-20261219/dispatcher/)
to one of two client CPUs cut native median dispatch lag from 696.5
to 1.3 µs at 6,500/s. Client CPU per two seconds grew from 477 to
2,411 ms. Of 108 RPC runs, three passed the peak lag check and none
also passed the matching ready-task control. This patch stays disabled.

## Next steps

- [Results at a glance](README.md)
- [Open performance work](../gap-audit.md)
- [Every study](../evidence/README.md)
