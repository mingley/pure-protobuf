# Reading several protobuf types from one descriptor pool

**December 15, 2026 · local dev-loop** · [Prior `ac45cd9`](https://github.com/mingley/pure-protobuf/commit/ac45cd913d978b866dd717feec9c18e589d899d8) → [New `f8794ca`](https://github.com/mingley/pure-protobuf/commit/f8794cafea8f8ce538c258ef7d8c3495e065997c) · [Reproduce](#reproduce-the-results)

With four readers alternating eight types, reading one packed ID took
**249 ns of CPU** with pbrs, down from **292 ns**. prost-reflect 0.16.5
took **245 ns**. The new pbrs p99 fell from 536 to 396 ns. The peer
still led at 280 ns.

Use one long-lived [descriptor pool](../reflection-packed-read/README.md)
and keep the descriptors it returns. The first type to compile a table
uses an inline slot. Other types share a locked map. The difference
matters most on short messages.

## Four readers

Each row gives medians in ns per owned read, including drop. Both time
columns use **prior pbrs / new pbrs / prost-reflect**. The last columns
use ratios within each of ten blocks, then take the median. A negative
change means pbrs used less CPU. A peer ratio above 1 favors pbrs.

`first` and `second` repeatedly read one warmed type each. Numbers
indicate how many warmed types the readers rotate through, starting
with the first. Each pool contains the same 64 message types.

| Input | Types | CPU | p99 | CPU change | Peer CPU / new |
| --- | --- | ---: | ---: | ---: | ---: |
| One ID | first | 348 / 245 / 242 | 561 / 365 / 266 | -28.6% | 0.98× |
| One ID | second | 405 / 297 / 249 | 761 / 490 / 280 | -27.5% | 0.81× |
| One ID | 2 | 314 / 253 / 244 | 546 / 366 / 261 | -18.0% | 0.94× |
| One ID | 8 | 292 / 249 / 245 | 536 / 396 / 280 | -12.8% | 0.93× |
| One ID | 64 | 296 / 274 / 249 | 541 / 506 / 280 | -7.5% | 0.90× |
| Scalar and label | 8 | 343 / 300 / 353 | 571 / 496 / 411 | -12.4% | 1.14× |
| Nested | 8 | 749 / 726 / 785 | 1,127 / 1,022 / 1,146 | -3.8% | 1.07× |
| 256 fixed32 | 8 | 3,201 / 3,232 / 4,220 | 3,630 / 3,355 / 6,260 | +1.6% | 1.31× |

Four readers used less CPU than the prior build in **16 of 20** cases
in both runs. They used less than prost-reflect in **11 of 20** in both.
The [first run](mixed.json.gz) recorded 1,254 µs of cgroup throttling.
The [same binaries run again](repeat-mixed.json.gz) recorded none.
For one ID across eight types the repeat measured 294 / 257 / 248 ns
CPU and 521 / 415 / 280 ns p99. No case reached a median 3×.

To test the cost of sharing one reference counter, we gave each worker
a separate `Arc::new((*pool).clone())` before timing. The workers still
share the inner pool, descriptors and table cache. With eight types and
one ID, the new build took 215 and 216 ns per read with those handles
versus 249 and 257 ns with one shared handle. This did not help every
case. Repeatedly reading the second type went from 297 to 331 ns
in the first run and from 316 to 349 ns in the repeat.

## One reader

| Input | Types | CPU | p99 | CPU change | Peer CPU / new |
| --- | --- | ---: | ---: | ---: | ---: |
| One ID | first | 91 / 89 / 107 | 121 / 111 / 131 | -2.3% | 1.20× |
| One ID | second | 113 / 111 / 105 | 141 / 136 / 131 | -2.1% | 0.96× |
| One ID | 2 | 104 / 99 / 106 | 141 / 136 / 140 | -5.7% | 1.07× |
| One ID | 8 | 112 / 105 / 105 | 150 / 136 / 141 | -4.9% | 1.01× |
| One ID | 64 | 119 / 112 / 109 | 151 / 150 / 146 | -3.5% | 0.98× |
| Scalar and label | 8 | 169 / 156 / 162 | 201 / 191 / 206 | -8.2% | 1.03× |
| Nested | 8 | 439 / 440 / 380 | 501 / 490 / 421 | -1.4% | 0.86× |
| 256 fixed32 | 8 | 3,036 / 3,112 / 3,952 | 3,380 / 3,440 / 6,710 | +1.3% | 1.27× |

One reader used less CPU than the prior build in **10 of 20** cases
in both runs, and less than prost-reflect in **12 of 20** in both.
With eight types, fixed32 used 1.3% and 2.1% more CPU than before.
For nested messages the change varied from −1.4% to +3.8%.

## Where time went

The [original profile](old.svg) for one packed ID across eight types
shows 235 simulated instructions in `table_for`. Of those, 196 went
to `parse_table_for` in the pool. The [new profile](new.svg) still
shows 196 there. The new code borrows the root table for the parse and
moves the caller's `Arc<DescriptorPool>` into the result. The map and
its lock are unchanged. [Peer profile](peer.svg)

A final check for uninitialized children cost 84 instructions on this
input. The [parser](../../../src/table.rs) can skip that walk if the
message started empty, its type has no required fields and the parse
resolved no nested types. Decoding a child, group, map entry or
MessageSet item records a resolution. Merging into a populated
message still checks the final tree, even when the new bytes contain
only a scalar.

| Eight types | Instructions before / after | Allocation requests | Bytes requested |
| --- | ---: | ---: | ---: |
| One ID | 1,399 / 1,305 | 2 | 728 |
| Scalar and label | 1,909 / 1,797 | 1 | 672 |
| Nested | 5,807 / 5,791 | 7 | 2,032 |
| 256 fixed32 | 21,583 / 20,214 | 3 | 15,064 |

The instruction counts include the loop and result drop. They come from
256 single-reader calls in Callgrind. A separate instrumented build
counted heap allocation and reallocation requests. The counts and bytes
did not change on any of the 20 inputs. These profiles show the work
done by one reader. They cannot measure four readers waiting on a lock.

## The original 17 inputs

The [original consumer](../reflection-packed-read/probe.rs) repeatedly
reads one type with a warm pool. Its loop and descriptor set differ
from the mixed-type test. Compare each change within its own harness.

| Input | CPU, prior / new / peer (ns) | p99, prior / new / peer (ns) |
| --- | ---: | ---: |
| Empty | 26 / 25 / 17 | 70 / 70 / 51 |
| One ID | 88 / 84 / 99 | 130 / 126 / 131 |
| 16 IDs | 341 / 339 / 388 | 380 / 396 / 421 |
| 256 IDs | 3,319 / 3,277 / 4,468 | 3,556 / 3,405 / 4,797 |
| 256 fixed32 | 2,991 / 2,917 / 4,106 | 3,135 / 3,050 / 4,282 |
| Scalar and label | 147 / 133 / 153 | 181 / 180 / 191 |
| Several fields | 467 / 438 / 510 | 511 / 536 / 581 |
| Nested | 384 / 384 / 359 | 441 / 460 / 411 |

The [12 blocks on CPU 4](paired.json.gz) and [repeat on CPU 3](repeat.json.gz)
both showed lower paired p99 for fixed32, by 2.9% and 6.8%. This
differs from the mixed-type results. Both showed higher p99 for 16 IDs,
unpacked fields declared by the schema, several fields and nested messages.
Nested CPU rose by 0.3% and 1.8% respectively. Neither run recorded
CPU throttling.

All 17 instruction counts fell, including 7.7% for one ID. Requests and
bytes were unchanged. The [before](before/setup.csv) and [after](after/setup.csv)
measurements also matched on allocations and retained bytes across
80 setup cases. All 32 [pool](before/pool.csv) measurements
[matched](after/pool.csv). With 1,024 nine-field types both builds
retained 5,276,724 bytes after registration and 6,290,500 bytes after
warming every type.

## Reproduce the results

From the repository root, print the two mixed-type reports and both
runs of the original consumer. The reports include CPU, elapsed time per
read, p50, p99, instruction counts and allocator requests.

```sh
python3 -B docs/evidence/reflection-short-read/results.py
python3 -B docs/evidence/reflection-short-read/repeat.py
python3 -B docs/evidence/reflection-empty-read/results.py docs/evidence/reflection-short-read
python3 -B docs/evidence/reflection-empty-read/repeat.py docs/evidence/reflection-short-read
```

To rebuild both revisions, use a new scratch directory, Linux CPUs 1–4,
Rust 1.100, protoc 35.1, Valgrind 3.24 and Python 3.12. The two commits
must be available locally. The host here was an AMD EPYC 9V74 with a
four-CPU quota.

```sh
bash docs/evidence/reflection-short-read/rerun.sh /tmp/pbrs-mixed
python3 -B docs/evidence/reflection-short-read/repeat.py --capture /tmp/pbrs-mixed/mixed
```

The [consumer](mixed.rs) uses the [locked dependencies](../reflection-person-20261207/consumer.lock)
and [same inputs](../reflection-packed-read/inputs.py) as the earlier
study. The [build script](build.sh) generates 64 identically shaped
recursive types and checks re-encoding against protoc for all four
inputs on every type. The harness warms both pools and drops each owned
result. Building the pool and finding descriptors by name are outside
the timed loop.

Each block rotates the order of the builds. The last five reverse
that order and the inputs. A single worker uses CPU 4. Four workers use
CPUs 1–4 with staggered starting types. After a barrier each worker
reads 16,384 messages, or 1,024 for fixed32. CPU is process time across
the workers divided by completed reads. A separate pass samples 2,048
elapsed times per worker and pools them for percentiles. These are local
measurements of reflection. [Generated bindings and gRPC](../../benchmarks.md#prost-and-tonic-results)
have separate workloads.

## Correctness and rollback

The [required-field tests](../../../tests/dynamic_required_merge.rs)
check pool identity after errors, recovery on the next merge, missing
root fields and incomplete children. [Pool tests](../../../src/dynamic.rs)
cover concurrent reads, replacement, clone isolation and foreign
descriptors. Both readers agreed with protoc on all 17 original inputs
and three rejections.

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge
./scripts/conformance.sh
```

The [Google v35.1 runner](conformance.json) passed 5,631 binary and JSON
cases and 909 text cases in each of two required runs and one recommended
run. Coverage stops at Edition 2023. Revert on any change to errors,
initialized fields or pool ownership. Recheck the
[dev-loop rule](../../plan/world-class/README.md#scoreboard) if any
one-ID instruction saving falls below 2% or another primary case adds
more than 1% to instruction counts or allocations.
