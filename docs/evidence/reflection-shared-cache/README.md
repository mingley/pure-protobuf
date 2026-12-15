# Sharing protobuf descriptors across readers

**December 15, 2026 · Linux, local measurements** · [Baseline `89e9463`](https://github.com/mingley/pure-protobuf/commit/89e9463ff207c9ec74c45390bc21efb2e983d3df) → [Runtime `073a4bf`](https://github.com/mingley/pure-protobuf/commit/073a4bf78f454c21030542be32f69e603b0112d9) · [Reproduce](#reproduce-the-results)

Four readers parsing one packed ID on the second warmed type used
**203 ns of CPU per read**, down from 297 ns. Their p99 fell from
451 to 250 ns. Across two runs, 17 of 20 inputs used less CPU than
before with one reader. The same count improved with four.

**Where pbrs still trails** · A single reader used more CPU than
prost-reflect on every nested case and on one ID across 64 types.
Timings varied across three ways of running the same peer.

For repeated reads, keep a [descriptor pool](../reflection-packed-read/README.md)
and the descriptors it returns. The first two message types to build a
parse table skip the map lookup on later reads. Each other type has its
own initialization slot in the pool’s descriptor index. This removes the
shared map lock. A read borrows its root table through validation.
The returned message still owns its data and pool handle.

## Warm reads

CPU and p99 are medians in ns per message in the first run, shown as
**previous pbrs / updated pbrs / prost-reflect 0.16.5 range**.
The last column compares updated and previous pbrs within each block,
then takes the median for each run. Negative means less CPU.

The first and second types each stay fixed for the whole measurement.
Numbers indicate how many types the workers cycle through, starting at
the first. Each pool has 64 measured types. The [fixtures](../reflection-packed-20261213/cases.py)
cover one packed int32, an integer and a string, a nested message with
repeated integers and flags, and 256 packed fixed32 values.

### Four readers

| Input | Types | CPU | p99 | Paired CPU change in both runs |
| --- | --- | ---: | ---: | ---: |
| One ID | first | 221 / 167 / 234–398 | 306 / 230 / 261–621 | -16.8% / -15.9% |
| One ID | second | 297 / 203 / 243–433 | 451 / 250 / 270–631 | -30.3% / -26.4% |
| One ID | 2 | 247 / 196 / 247–351 | 360 / 221 / 276–546 | -23.4% / -22.3% |
| One ID | 8 | 249 / 199 / 214–409 | 366 / 220 / 271–626 | -21.2% / -17.8% |
| One ID | 64 | 275 / 203 / 264–419 | 450 / 250 / 281–646 | -24.5% / -27.6% |
| Scalar fields | second | 388 / 224 / 352–635 | 486 / 260 / 406–982 | -41.9% / -31.5% |
| Scalar fields | 64 | 315 / 245 / 353–740 | 536 / 345 / 411–1,042 | -22.2% / -13.9% |
| Nested | second | 992 / 931 / 767–1,812 | 1,272 / 1,166 / 886–2,318 | -5.7% / -4.4% |
| Nested | 64 | 728 / 677 / 779–1,806 | 1,056 / 972 / 902–2,374 | -8.0% / -3.5% |
| 256 fixed32 | second | 3,392 / 3,207 / 4,056–4,844 | 3,806 / 3,816 / 4,757–6,815 | -5.3% / -3.6% |
| 256 fixed32 | 64 | 3,229 / 3,316 / 4,112–4,717 | 3,470 / 3,350 / 4,822–5,964 | -2.8% / +4.7% |

### One reader

| Input | Types | CPU | p99 | Paired CPU change in both runs |
| --- | --- | ---: | ---: | ---: |
| One ID | first | 90 / 90 / 105–107 | 120 / 116 / 131–141 | -4.9% / +5.4% |
| One ID | second | 106 / 94 / 105–108 | 140 / 120 / 130–140 | -11.1% / -19.6% |
| One ID | 2 | 97 / 93 / 105–106 | 130 / 111 / 140–141 | -4.4% / -11.4% |
| One ID | 8 | 104 / 106 / 105–107 | 140 / 130 / 140–141 | +2.1% / -4.7% |
| One ID | 64 | 112 / 117 / 109–112 | 150 / 141 / 141–146 | +1.0% / -0.5% |
| Scalar fields | second | 155 / 132 / 155–161 | 180 / 170 / 196 | -14.8% / -16.3% |
| Scalar fields | 64 | 167 / 161 / 162–174 | 210 / 200 / 201–210 | -2.5% / -2.9% |
| Nested | second | 422 / 390 / 367–370 | 470 / 536 / 401–406 | -7.2% / -9.7% |
| Nested | 64 | 449 / 437 / 378–389 | 586 / 536 / 431–531 | -2.7% / -4.6% |
| 256 fixed32 | second | 3,099 / 3,020 / 3,773–3,904 | 3,370 / 3,105 / 4,462–4,917 | -2.6% / -3.1% |
| 256 fixed32 | 64 | 3,107 / 3,041 / 3,798–3,911 | 3,235 / 3,484 / 4,612–6,660 | -2.0% / -3.8% |

### Why the peer numbers span a range

The [standalone reader](peer.rs) builds only the prost-reflect pool.
The other two executables also initialize the previous or updated
pbrs pool before timing the same peer code. For four readers on the
second type, prost-reflect used 433, 247 and 243 ns of CPU respectively
for one ID. The cause of this spread remains open. The ranges describe
the three medians in the first run.

Comparing within blocks against **all three** peer setups in both runs,
pbrs used less CPU in 13 of 20 cases with one reader and 16 with four.
No 3× result held across setups. The first run recorded no cgroup
throttling. The repeat recorded 4,779 µs. The ownership and scaling
controls recorded none.

Single-reader p99 on the second nested type rose 14.8% in the first
run and fell 9.6% on the second CPU. Four readers rotating 64 types
with 256 fixed32 values used 2.8% less CPU, then 4.7% more.
[Generated messages and gRPC](../../benchmarks.md#prost-and-tonic-results)
use separate benchmarks.

## What the readers share

The [four-reader control](sharing.rs) changes one kind of sharing at a time.
These are CPU ns per owned read for **previous / updated pbrs**.
Each worker uses the same wire bytes.

| One ID | Shared handle | Separate handles | Separate tables | Separate descriptors too |
| --- | ---: | ---: | ---: | ---: |
| first | 223 / 201 | 197 / 182 | 194 / 191 | 90 / 87 |
| second | 319 / 199 | 344 / 195 | 195 / 196 | 109 / 87 |
| 2 | 262 / 193 | 219 / 148 | 160 / 157 | 102 / 87 |
| 8 | 256 / 195 | 227 / 141 | 145 / 149 | 108 / 101 |
| 64 | 271 / 196 | 249 / 142 | 143 / 147 | 116 / 109 |

Separate handles wrap a clone of the same pool for each reader. Separate tables use
copy-on-write to split the pools while retaining identical descriptor
addresses. The last column registers a fresh copy of every descriptor
in each worker’s pool. The control checks pointer identity and re-encoding
before timing. Private copies cost extra memory and setup time.

With separate handles and a shared table, the second type fell from
344 to 195 ns. With separate tables it held near 196 ns. Private
descriptors still helped. That last step also changes memory layout,
so these differences cannot price an individual atomic operation.

## Large pools

[This control](scaling.rs) registers distinct one-field types and reads
one packed ID. The first pass includes table construction. Warm passes
read 65,536 messages in registration order or bit-reversed order.
Scattered p99 uses 8,192 additional reads. All values are ns per read,
**previous / updated pbrs**.

| Types | First pass CPU | Warm in order | Warm scattered | Scattered p99 |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 4,196 / 4,174 | 91 / 74 | 91 / 75 | 130 / 110 |
| 8 | 563 / 477 | 98 / 86 | 99 / 91 | 136 / 126 |
| 64 | 474 / 341 | 103 / 91 | 110 / 94 | 146 / 126 |
| 256 | 486 / 359 | 104 / 96 | 114 / 99 | 150 / 131 |
| 1,024 | 502 / 413 | 108 / 97 | 122 / 107 | 196 / 160 |
| 4,096 | 565 / 455 | 121 / 111 | 160 / 160 | 295 / 291 |

At 4,096 types both scattered medians rounded to 160 ns. Within
blocks the updated code used 1.5% more CPU. A pool now reserves
one slot per registered descriptor, including types never read.
[Before](before/pool.csv) and [after](after/pool.csv) measurements for
1,024 nine-field types show the tradeoff.

| Retained bytes | Previous | Updated | Change |
| --- | ---: | ---: | ---: |
| After registration | 5,276,724 | 5,309,436 | +32,712 |
| After all types warmed | 6,290,500 | 6,271,996 | −18,504 |

A one-type pool retained eight additional bytes. The [next experiment](../../gap-audit.md)
will vary the fraction of registered types that callers actually read.

## Instructions and allocations

The second type needed **1,132 vs. 1,328** instructions for one
packed ID (−14.76%) and **1,621 vs. 1,820** for scalar fields (−10.93%).
On the first type, nested reads added 0.85% and 256 fixed32 values
added 0.72%. Counts are from one reader across 256 parses.

On the [17 original inputs](../reflection-packed-read/README.md),
16 needed fewer instructions and empty input stayed level. Allocator
requests and bytes matched the previous pbrs version for all 37 read
cases. The 80 setup controls also matched on requests, requested bytes
and retained bytes. Compare the [previous setup](before/setup.csv)
with the [updated setup](after/setup.csv).

CPU time varied on those 17 inputs. Reading 256 doubles used 0.7%
more CPU in the first run and 0.6% more in the repeat. Reading one
ID used 2.2% less and 8.1% less. Neither run recorded throttling.

One ID still needs two allocator calls and 728 requested bytes per
read. The nested case needs seven calls and 2,032 bytes, compared
with four calls and 1,792 bytes in prost-reflect. These counts include
the owned result and temporary storage.

Callgrind profiles for one ID across eight types cover [previous pbrs](old.svg),
[updated pbrs](new.svg), [standalone prost-reflect](peer.svg) and
the peer in the [old](peer-old.svg) and [new](peer-new.svg) mixed binaries.

## Reproduce the results

Print both runs of the 20 mixed reads, ownership and scaling controls, plus the
original 17 reads and setup measurements. The second command replays the 17
reads on the second CPU.

```sh
python3 -B docs/evidence/reflection-shared-cache/results.py
python3 -B docs/evidence/reflection-empty-read/repeat.py docs/evidence/reflection-shared-cache
```

To rebuild, run the following from the repository root with both commits
available locally. Use a new output directory. This host had an AMD EPYC 9V74,
Linux CPUs 0–4, a four-CPU quota, Rust 1.100, protoc 35.1, Valgrind 3.24 and
Python 3.12.

```sh
bash docs/evidence/reflection-shared-cache/rerun.sh /tmp/pbrs-cache
```

The [consumer](../reflection-short-read/mixed.rs) uses [locked dependencies](../reflection-person-20261207/consumer.lock) and loads 64
recursive types with identical fields. It warms every type in order and checks
both codecs against protoc’s expected bytes. Each timed read parses and drops an
owned message. Pool creation and name lookup happen before timing.

Each run rotates five reader configurations over ten blocks and reverses program
and input order for the last five. One reader uses CPU 4, then CPU 3. Four
readers use CPUs 1–4, then 0–3, with staggered starting types. Each worker reads
16,384 inputs or 1,024 for the fixed-width case. CPU is process time divided by
completed reads. A separate pass pools 2,048 wall-time samples per worker for
p50 and p99. See [block records](mixed.json.gz) and the [report](results.py) for
elapsed time, instructions, allocations and all slower cases.

The [pool tests](../../../src/dynamic.rs) start four readers on the same cold
type and three readers on different types. They also check replacement, release
and copy-on-write isolation. [Merge tests](../../../tests/dynamic_required_merge.rs) cover recursive validation and
recovery after errors.

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge
./scripts/conformance.sh
```

The [Google v35.1 runner](conformance.json) passed 5,631 binary and JSON
cases plus 909 text cases in each of two required runs and one recommended
run. The runner covers through Edition 2023. Revert on any change to
pool identity, foreign descriptor mutation or required-field validation.
This [development check](../../plan/world-class/README.md#scoreboard)
requires at least 2% fewer instructions on the two targeted second-type reads
and at most 1% more instructions or allocations on any primary input.
