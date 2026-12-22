# Write-once pages for short edits

This [disabled experiment](pages.patch) extends [promotion](../promotion/promotion.patch)
in the same export of `353b28fc`. Its target is the cost of constructing
and cloning separate headers when editing half of a large parsed array.

[Primary results](tables.md) · [One to three edits](controls/tables.md)
· [Clusters and disposal](probes/tables.md) · [Page costs](costs.md)
· [Checks](checks.txt) · [Build](versions.txt) · [Probe build](probes/versions.txt)

## Decision

**Keep pages disabled.** Cloning an already frozen, half-edited run of
1,024 distinct eight-byte values took under 150 ns with either allocator.
Constructing and editing it still took roughly three times the CPU of
C upb. C won all 208 paired parse-and-edit comparisons in the primary
matrix. Fully edited variable-width bytes, variable-width UTF-8 and
singleton clones lost every block against both Rust controls on both
allocators.

| Allocator · edits to 1,024 distinct values | Operation | Base | Repeat | Pages | C | Wins vs Rust | Wins vs C |
|---|---|---:|---:|---:|---:|---:|---:|
| glibc · one | Clone | 1,400.5 | 1,430.9 | 135.1 | 7,402.3 | 8/8 | 8/8 |
| glibc · half | Parse + edit | 43,140.6 | 43,251.4 | 26,576.0 | 8,511.6 | 8/8 | 0/8 |
| glibc · half | Clone | 29,007.5 | 28,812.7 | 147.3 | 7,413.0 | 8/8 | 8/8 |
| glibc · all | Clone | 4,239.4 | 4,144.7 | 145.8 | 7,300.7 | 8/8 | 8/8 |
| jemalloc · one | Clone | 1,461.5 | 1,501.6 | 133.7 | 7,541.8 | 8/8 | 8/8 |
| jemalloc · half | Parse + edit | 31,949.3 | 32,689.5 | 24,675.9 | 8,661.5 | 8/8 | 0/8 |
| jemalloc · half | Clone | 19,985.6 | 20,080.2 | 143.1 | 7,490.9 | 8/8 | 8/8 |
| jemalloc · all | Clone | 4,488.8 | 4,403.5 | 143.0 | 7,322.2 | 8/8 | 8/8 |

These are median process CPU ns/message over eight balanced orders.
A Rust win requires beating both runs of the identical baseline binary.
Of 30 primary clone cases, pages beat both Rust runs and C in every
block for 12 cases per allocator. Rust binaries were rebuilt for each
experiment. Only within-run ratios are paired.

The boundary controls changed positions 0, 342 and 684 in a run of
1,024 distinct eight-byte values. Parsing, editing and dropping took
815.3 ns on glibc and 1,028.9 ns on jemalloc, beating both baseline
runs and C in every block. With only eight values, three edits took
351.8 and 345.6 ns against C at 112.3 and 111.4 ns. C also won every
block for three 512-byte replacements.

The [cluster probes](probes/tables.md) varied the edit locations.
Three adjacent writes took 824 ns on glibc and 854 ns on jemalloc for
1,024 distinct values. Repeating the same position twice won all eight
blocks against both Rust controls on glibc and lost all eight on
jemalloc. C won every parse-and-edit block on both contiguous and
alternating halves for bytes and labels.

Dropping a fully edited 1,024-value byte array on another thread took
886 ns on glibc and 1,039 ns on jemalloc, down from 15,416 and 16,594 ns
for base Rust. Pages beat C in seven blocks on glibc and zero on jemalloc.
For three adjacent edits, glibc remote drop regressed from 145 to 200 ns.

## Lifetime and retention

For 1,024 distinct eight-byte values, each cell shows baseline Rust,
pages and C upb. Calls include parsing with all edits or just the next
clone. Byte counts use requested sizes over the two-generation trace.

| Edits | Parse + edit calls | Clone calls | Peak bytes | Live bytes after clear |
|---|---:|---:|---:|---:|
| One | 8 / 4 / 8 | 7 / 2 / 6 | 43,968 / 11,056 / 104,808 | 27,400 / 10,944 / 27,336 |
| Three | 14 / 9 / 8 | 11 / 2 / 6 | 44,096 / 12,248 / 104,808 | 27,464 / 12,136 / 27,336 |
| Half | 1,548 / 549 / 8 | 1,036 / 2 / 6 | 84,800 / 32,088 / 104,808 | 47,816 / 31,976 / 27,336 |
| All | 3,085 / 1,061 / 8 | 4 / 2 / 6 | 84,672 / 32,088 / 104,808 | 17,032 / 31,976 / 27,336 |

Pages retain the original run even when every value changed. After
clearing a fully edited message, pages held 14,944 more bytes than
base Rust until drop. At the end of every trace Rust retained one
288-byte thread-local spare and C retained zero bytes. Half edits
of variable-width bytes raised peak bytes from 94,689 to 95,591.
Variable-width UTF-8 rose from 92,202 to 93,066. One 512-byte
replacement among 32 raised peak bytes from 19,472 to 19,616.

## Ownership and cost

The first two short edits stay beside the original run. Starting with
the third distinct short edit in a run of at least 32 entries, allocate
a directory with one entry per 32 values and one page per touched group.
An exclusive generated setter initializes each cell at most once.
External owners drop before publication. All edits disable raw wire
forwarding.

Cloning permanently freezes the entire directory before sharing it via
`Arc`. Nested copies follow the same path. Arena fusion transfers the
array. A repeat, a write after freezing, a long value, an append or raw
access publishes ordinary slots. Existing page indices still resolve
through immutable edits. Clones rebind these indices to their own slot
storage. No borrowed bytes move.

[Umbra, Fig. 4](https://www.cidrdb.org/cidr2020/papers/p29-neumann-cidr20.pdf)
stores up to 12 bytes inside a string header. This experiment uses the
kernel's existing `InlineBytes` capacity of 14 bytes on x86-64.
[Bolívar Puente, §§3.3 and 6.2](https://public.sinusoid.es/misc/immer/immer-icfp17.pdf)
separates leaf width from branching factor and requires uniqueness up to
the root before mutating shared trees. Freezing the directory avoids
inferring permission from the reference count of a single page.

One short edit needs constant storage. The third pays for the directory.
For `n` entries and `p` touched pages after the first two edits, the
x86-64 model predicts `40 + 16 × ceil(n/32) + 640 × p` extra live bytes.
That includes the shared owner, one directory entry per group and 32
20-byte cells per allocated page. For 1,024 values, the estimated cost
is 1,192 bytes at three edits, 10,792 for a contiguous half and 21,032 for
an alternating half. The [model](costs.py) matched request counts,
requested bytes and live bytes relative to one edit in all 22 modeled
cases on both allocators. The separate cluster probes record CPU only.
The contiguous-half estimate has no matching heap trace.

A borrowed nonempty byte value still needs a temporary input allocation.
The pinned [upb clone](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/upb/message/copy.c#L136-L155)
copies payloads through a [bump allocator](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/upb/mem/internal/arena.h#L73-L91).
Its heap counters measure backing blocks. The [allocation limits](../../validation.md)
apply. In particular, the meters exclude stack, process RSS and
allocator-internal transients.

## Coverage

All nine generated cases passed natively and under strict-provenance
Miri. All 234 native runtime tests and 13 focused byte-run Miri tests
passed. Miri excluded C, the allocator hooks and the timers. Both Rust
builds and C matched canonical bytes on the 51 primary inputs and 15
boundary controls. All 30 [detached transfers](../promotion/probes/README.md#work-measured)
passed with both allocators.

The [primary CPU](timing.csv.gz) and [boundary CPU](controls/timing.csv.gz)
samples use process CPU time. [Cluster and disposal samples](probes/samples.csv.gz)
use thread CPU time. Disposal excludes preparation, transfer and thread
teardown. Both workers shared one CPU. [Primary](heap.csv.gz) and
[boundary](controls/heap.csv.gz) heap traces run separately. The driver
clones the same prepared source during warmup and measurement, so
reported clone times exclude the initial freeze. The first write after
a paged clone creates a full slot vector. This operation has
correctness coverage but no CPU or heap measurements.

## Replay

Local dev-loop, Linux x86-64, Rust 1.100.0 and GCC 14.2. The primary
and boundary measurements used [b33dc71f5](https://github.com/mingley/pure-protobuf/commit/b33dc71f5d962262870d01edb3eda93c2ba15a7f)
on December 20, 2026 UTC. The machine restarted during the cluster
and disposal run. We repeated the entire probe matrix on December 22
using the same patch and the [probe drivers](../promotion/probes/) from `642e7d80c`. The executables,
input table and drivers matched the [recorded hashes](probes/versions.txt).
Both environments reported AMD EPYC 9V74. All runs used CPU 3
and an exclusive lock against concurrent builds and benchmarks.
Compare arms within the same block.

The prebuilt FASTTABLE archive was supplied as the optional third
argument to both builds. The commands below rebuild it instead.

Use the [original prerequisites](../../README.md#reproduce) with a fresh
absolute output directory. Exclude concurrent timings and builds during
measurements. The wrapper adds [private page and unwind checks](raw.rs)
and [generated ownership checks](threads.rs) to the existing checks.
The probe build uses an independent export and the same FASTTABLE archive.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
s=$d/sparse
p=$s/pages
q=$s/promotion/probes
out=$(mktemp -d)/pages
cpu=3
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=1
export PBRS_VARINT_BULK_N=500000
bash scripts/fetch-protobuf.sh
bash "$p/build.sh" "$out" "$PWD/third_party/protobuf"
for mode in native miri; do
    bash "$d/verify.sh" "$out" "$mode"
    bash "$out-arm/sparse/raw.sh" "$out" "$mode"
done
bash "$q/build.sh" "$out" "$PWD/third_party/protobuf"
for mode in check heap timing; do
    taskset -c "$cpu" python3 -B "$d/screen.py" "$out" "--$mode"
    taskset -c "$cpu" python3 -B "$s/controls.py" "$out" "--$mode"
    if [[ $mode != heap ]]; then
        taskset -c "$cpu" python3 -B "$q/probe.py" "$out" "--$mode"
    fi
done
```

Verify the saved tables using Python 3.11 or later. The frozen primary
and boundary reports call the candidate `compact`. The probe printer
uses the experiment name in the headers.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
s=$d/sparse
p=$s/pages
q=$s/promotion/probes
python3 -B "$s/counters.py" "$p"
python3 -B "$p/costs.py" "$p" | diff -u "$p/costs.md" -
python3 -B "$d/report.py" "$p" | sed '$d' | diff -u "$p/tables.md" -
python3 -B "$s/controls.py" "$p" --report | sed '$d' | diff -u "$p/controls/tables.md" -
python3 -B "$q/tables.py" "$p/probes" | sed -e 's/Promotion/Pages/g' -e 's/promotion/pages/g' -e '$d' | diff -u "$p/probes/tables.md" -
```
