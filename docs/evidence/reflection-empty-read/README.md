# Empty and short protobuf reads with runtime descriptors

**December 15, 2026 · local dev-loop** · [Prior `d883b0d`](https://github.com/mingley/pure-protobuf/commit/d883b0d8339cff3bb2d5c581d863957d19899ed3) → [New `6c7f2a9`](https://github.com/mingley/pure-protobuf/commit/6c7f2a9fc82bc80e05c32ace2b95fc4e543098d7) · [Reproduce](#reproduce-the-results)

Reading one packed ID with a shared descriptor pool fell from **106 to
86 ns** of CPU time. prost-reflect 0.16.5 took **102 ns**. An empty
message fell from **49 to 26 ns**, still behind prost-reflect at **17 ns**.

These results cover owned `DynamicMessage` reads, including drop.
[Generated messages and gRPC](../../benchmarks.md#prost-and-tonic-results)
have separate comparisons. For a service reading many messages, reuse
the pool and the descriptor it returned. The [first read](#what-changes-on-the-first-read)
can cost much more.

## All 17 inputs

CPU times are medians in ns per message across 12 blocks on CPU 4.
The p50 and p99 columns give elapsed percentiles for new pbrs /
prost-reflect. The last column is the median paired CPU ratio.
Values above 1 favor pbrs.

| Input | Prior pbrs CPU | New pbrs CPU | prost-reflect CPU | p50 | p99 | Peer / new |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty | 49 | 26 | 17 | 41 / 40 | 70 / 51 | 0.670× |
| One ID | 106 | 86 | 102 | 100 / 120 | 121 / 140 | 1.167× |
| 16 IDs | 360 | 343 | 385 | 350 / 391 | 380 / 416 | 1.127× |
| 256 IDs | 3419 | 3347 | 4506 | 3285 / 4367 | 3460 / 5548 | 1.355× |
| Two packed runs | 3426 | 3392 | 4529 | 3325 / 4437 | 4216 / 5238 | 1.343× |
| Packed then unpacked | 4579 | 4484 | 8523 | 4356 / 8343 | 4958 / 20736 | 1.911× |
| One tag per ID | 5701 | 5667 | 12596 | 5483 / 12254 | 8318 / 26465 | 2.229× |
| Mixed varint widths | 3644 | 3603 | 4670 | 3520 / 4522 | 4106 / 6930 | 1.283× |
| 256 negative ones | 4233 | 4116 | 5129 | 4041 / 4863 | 5373 / 7682 | 1.248× |
| 256 fixed32 | 3039 | 3042 | 4201 | 2954 / 4092 | 4717 / 5173 | 1.375× |
| 256 doubles | 3090 | 3041 | 4143 | 2945 / 4012 | 3145 / 4426 | 1.357× |
| Zigzag | 3439 | 3387 | 4535 | 3305 / 4362 | 3646 / 6714 | 1.334× |
| Bool | 3395 | 3328 | 4337 | 3255 / 4216 | 3726 / 4712 | 1.307× |
| Unpacked by schema | 5636 | 5561 | 13297 | 5443 / 12900 | 8462 / 26519 | 2.382× |
| Scalar and label | 167 | 148 | 153 | 160 / 160 | 181 / 196 | 1.037× |
| Several fields | 492 | 474 | 517 | 471 / 521 | 511 / 586 | 1.090× |
| Nested child | 390 | 377 | 362 | 380 / 371 | 431 / 411 | 0.963× |

On CPU 4, pbrs used less CPU than prost-reflect in every block on 14
inputs. It lost every block on empty input. The scalar and nested
cases split 10–2 and 2–10 respectively. No median reached 3×. The
[second CPU](repeat.json.gz) confirmed the short-read gains. One ID
took 108 → 89 ns vs. 102 ns and empty input took 51 → 26 ns vs. 17 ns.

**Watch fixed32 tails.** The median p99 for 256 words rose from 3,315
to 4,717 ns on CPU 4 and from 3,430 to 3,606 ns on CPU 3. Seven of
12 blocks on each CPU had a higher p99. Comparing within each block,
the median p99 increase was 1.8% and 4.2% respectively. The median
paired CPU change was −0.2% and +1.4%. For one tag per ID, the p99
change switched direction between CPUs. Each block samples 4,096
individual calls for percentiles. Neither run recorded CPU throttling.

## Where did the work go?

We expected an empty input to spend much of its time finding a table
it never reads. In the [original profile](before/pbrs.svg),
`hash_one`, `DefaultHasher::write` and `parse_table_for` accounted for
216 of 557 simulated instructions per read. In the
[new profile](after/pbrs.svg) all three disappear. The bounded check
in `merge_bytes` now accounts for most of the 390 instructions.

The empty read saved 30% of instructions and the one-ID case fell
from 1,400 to 1,221 (13%). All 17 counts fell. Warm allocation counts
and requested bytes stayed the same, including zero requests for
empty input and two requests totaling 728 bytes for one ID. This
meets the local [instruction and allocation rule](../../plan/world-class/README.md#scoreboard).

## What changes on the first read?

These controls use hand-built schemas with optional int32 fields.
Each fresh pool gets exactly one read. The warmed pool has already
parsed two nonempty messages of different types. The first type uses
the inline slot and the second uses the map. Registration happens outside
the measurement.

The table shows median CPU ns per empty read over eight batches.
Requests count allocations and reallocations. Retained bytes are the
extra live bytes after dropping the result while keeping the pool alive.

| Descriptor | Fields | Before | After | Requests before / after | Retained bytes before / after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Warmed pool | 9 | 47.1 | 21.1 | 0 / 0 | 0 / 0 |
| Second warmed type | 9 | 47.3 | 21.1 | 0 / 0 | 0 / 0 |
| Fresh pool | 9 | 563.6 | 31.1 | 7 / 0 | 1,056 / 0 |
| No pool | 9 | 245.8 | 17.8 | 6 / 0 | 0 / 0 |
| Same name, different owner | 9 | 273.0 | 20.4 | 6 / 0 | 0 / 0 |
| Warmed pool | 16 | 47.5 | 27.6 | 0 / 0 | 0 / 0 |
| Warmed pool | 17 | 45.9 | 27.8 | 0 / 0 | 0 / 0 |
| Warmed pool | 1,024 | 46.4 | 27.8 | 0 / 0 | 0 / 0 |
| Fresh pool | 1,024 | 65,668.4 | 50,816.9 | 7 / 6 | 49,776 / 49,660 |

The nine-field schema avoids the first allocation of a table. With a
pool, the shortcut stops above 16 fields. At 1,024 fields each fresh
batch has only eight reads, so its timings are especially noisy.
[Before](before/setup.csv) and [after](after/setup.csv) include every
batch and the corresponding nonempty scalar controls.

For a nine-field scalar in the warmed pool, the first type went from
101.9 to 76.5 ns and the second from 101.0 to 95.8 ns. The first
nonempty read of a fresh pool behaved differently. It went from 400
to 630 ns after a batch of empty reads, despite one fewer allocation.

[Reversing the batches](order.py) showed why input order matters.
Each read still gets a separate pool. The old empty read built a table
and the new one skipped it, so the two scalar batches followed
different allocation workloads. Here are the [eight-batch medians](order.csv)
from the same executables with both orders. A first scalar read on its
own showed little difference for this schema.

| Nine fields, fresh pool | Empty first, before / after (ns) | Scalar first, before / after (ns) |
| --- | ---: | ---: |
| Empty | 530 / 34 | 334 / 32 |
| Scalar | 383 / 563 | 584 / 578 |

## What does a registered descriptor cost?

The first table that a pool caches lives in a `OnceLock`. Repeated
reads of that descriptor avoid hashing and the read lock. Registration
order does not choose the type. Two cold readers may build the same
table, but both return the shared result. Other types still use the
locked map.

The pool owns the descriptor while its address is indexed. Replacing
the registration for that type clears the slot and leaves other tables intact.
Clones share tables until a mutation splits the pools. Foreign
descriptors stay uncached, even with a matching name.

We tried reserving a slot for every registered type. That used more
memory in large pools that parse just a few types. One slot added 24
bytes per pool at registration across the tested sizes. A pool that
used only one table saved 92 bytes because its map stayed empty.

| Nine-field types | Stage | Prior retained bytes | New retained bytes |
| ---: | --- | ---: | ---: |
| 1 | Registered | 5,836 | 5,860 |
| 1 | First read | 6,892 | 6,800 |
| 1,024 | Registered | 5,276,700 | 5,276,724 |
| 1,024 | All tables used | 6,290,476 | 6,290,500 |

[Pool controls](pool.rs) track requests, bytes requested and live bytes
after registration, one read, first reads of all remaining types and a
second pass. [Before](before/pool.csv) and [after](after/pool.csv) also
include empty schemas and pools with 8 and 64 types. These figures
count heap allocations through Rust's allocator. They exclude allocator
overhead and stack space.

## When can a read skip the table?

Use a [shared descriptor pool](../reflection-packed-read/README.md) for
repeated reads. A message can be valid on an empty wire, but a required
field can still be missing. Even merging zero bytes into a message can
fail if one of its children is incomplete.

[The reader](../../../src/dynamic.rs) checks the descriptor directly
when there are no input bytes, no populated fields and the depth is
valid. For strict reads with a pool, it scans at most 16 declared fields.
Wider schemas keep the table lookup. Without a pool, scanning the
descriptor can avoid compiling a new table for each empty read.
When the scan finds a required field, the usual validator reports the
error. A zero-length packed field still has a tag and a length on the
wire, so it takes the normal parser.

**If you prewarm a pool**, parse a representative nonempty message
before timing. An empty slice may leave the table unbuilt. For example,
when checking the packaged crate against the [72 growth cases](../reflection-packed-growth/growth.rs),
we used `&[0x0a, 0]` (an empty run of packed IDs in this schema)
for both warm-up calls. All 72 allocation and retention rows matched
the [earlier results](../reflection-packed-growth/after/growth.csv).

We rejected an unbounded scan because it slowed warmed reads on wide
schemas. We also tried borrowing the root table. That saved instructions
for one ID but increased CPU time for 256 packed IDs in a separate trial.
The parser still owns a handle to its root table for the full parse.

## Reproduce the results

Print CPU time, elapsed time, p50, p99, Callgrind instruction counts and
allocations for [all 17 inputs](../reflection-packed-read/README.md).
The script also prints the [80 setup controls](setup.rs) and [32 pool measurements](pool.rs).

```sh
python3 -B docs/evidence/reflection-empty-read/results.py
python3 -B docs/evidence/reflection-empty-read/repeat.py
python3 -B docs/evidence/reflection-empty-read/order.py
```

To rebuild, choose an available CPU and a new output directory. This
run used CPUs 4 and 3 on an AMD EPYC 9V74, Rust 1.100, Linux, Python 3.12,
Valgrind 3.24 and protoc 35.1.

```sh
taskset -c 4 bash docs/evidence/reflection-empty-read/rerun.sh /tmp/pbrs-empty
python3 -B docs/evidence/reflection-empty-read/results.py /tmp/pbrs-empty/run
taskset -c 3 python3 -B docs/evidence/reflection-empty-read/repeat.py --capture /tmp/pbrs-empty/run
taskset -c 4 python3 -B docs/evidence/reflection-empty-read/order.py --capture /tmp/pbrs-empty/run
```

The [runner](rerun.sh) builds the [public consumer](../reflection-packed-read/probe.rs)
against both revisions. Each timed operation borrows identical bytes
and drops an owned message. The [12 blocks](paired.json.gz) use all six
reader orders, then repeat with reversed inputs. A [second CPU](repeat.json.gz)
ran the same binaries. The
[before](before/data.json.gz) and [after](after/data.json.gz) archives
include the environment, hashes, allocation counts and instruction profiles.

## Validation and rollback

Both readers agreed with protoc on 17 valid inputs and three rejections.
All 85 [dynamic](../../../tests/dynamic.rs) and
[required-field](../../../tests/dynamic_required_merge.rs) tests passed
on both runtimes. Two [pool tests](../../../src/dynamic.rs) check four concurrent
readers, replacement and a copy-on-write split. The integration tests
cover required fields at the end of a schema,
clearing, partial children, depth limits, unknowns and foreign descriptors.

```sh
cargo test --locked -p pbrs --test dynamic --test dynamic_required_merge
./scripts/conformance.sh
```

[Google v35.1](conformance.json) passed 5,631 binary and JSON cases plus
909 text cases per run, twice in required mode and once in recommended
mode. The runner covers through Edition 2023. Local checks also passed
474 focused tests, 253 reflection-only tests on each of Rust 1.85 and
1.100, Clippy and cargo-deny.

Revert for any change to errors, field presence or descriptor lifetime.
Recheck the [performance gate](../../plan/world-class/README.md#scoreboard)
if the empty read saves under 2% of instructions or any primary case adds
over 1% to instructions or allocation counts.
