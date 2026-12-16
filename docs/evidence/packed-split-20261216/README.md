# Building a message with 16 packed IDs

**PK-14o · local measurements · December 16, 2026.** The generated
`Ids::set_ids(0..16)` and drop cost 60.31 ns before the
[change](split.patch) and 44.92 ns after it. Prost 0.14.4 took 8.53 ns
for the matching construction. Median paired speedup over base was
**1.323×**. The candidate achieved **0.188× Prost**. This isolates
construction in a generated consumer. The wider benchmark suite still
needs a fresh run.

| Consumer | Base / new CPU ns | Base / new instructions | Paired speedup | Wins |
| --- | ---: | ---: | ---: | ---: |
| Constant 16 IDs | 60.31 / 44.92 | 615 / 391 | 1.323× | 16/16 |
| Constant 256 IDs | 108.24 / 96.47 | 1,510 / 1,286 | 1.139× | 15/16 |
| Empty range | 11.32 / 10.09 | 81 / 64 | 1.116× | 16/16 |
| Replace 16 IDs | 116.30 / 84.30 | 1,284 / 835 | 1.374× | 15/16 |
| Construct and serialize 16 IDs | 120.63 / 105.12 | 1,564 / 1,340 | 1.167× | 15/16 |

## Transfer the vector into a private cache

[Base](base.svg) initializes a private cache using the synchronization
path for publishing a new value. [The new constructor](new.svg) initializes
it directly from the vector. It lets the compiler see the transfer out of
`Repeated` while keeping allocation of `PackedInner` out of line.
Parsed messages keep their lazy decoding path. Compared with the previous
[conversion](../packed-conversion-20261212/README.md) and
[collection](../packed-collect-20261212/README.md) trials, this version
splits at the allocation boundary and changes no generated code.

The uninstrumented setter profile loses a free and a malloc path.
The counting allocator makes allocations observable. Its separate build
still records three requests and 256 bytes for both 16-ID setters.
All 17 pbrs workloads use the same instrumented allocations and bytes
as base. All nine setter cases use fewer instructions. The eight other
ID controls matched base except append, down one instruction. Do not
assume another compiler will elide temporary storage.

## Avoid resetting an empty encoding cache

In the first trial, disassembling the two release executables showed that
the refill case calls `FixedU32::force_vec` in both builds. It shares a
loop with copy and move, whose generated setter branches changed. It
never calls the new constructor itself.

The [refinement](split.patch) also drops bytes with
`i.encoded.take()` on mutable access. This still invalidates an encoding
from a prior write. The little-endian generated fixed32 writer generally
borrows decoded words directly, leaving the cache empty. In this build
the refill loop takes one fewer instruction than the first trial.
Different code placement can influence timing too.

The [longer recheck](controls.json) compared the combined patch
to the original baseline. It included two identical base processes
and one candidate in each of 24 blocks, rotating all six execution
orders. The changes below are paired median differences against the
mean of each block's baseline runs.

| Operation | CPU | Elapsed | CPU wins |
| --- | ---: | ---: | ---: |
| Build 16 IDs | −24.44% | −24.47% | 24/24 |
| Refill 16 fixed32 words | −3.67% | −3.89% | 19/24 |
| Refill 256 fixed32 words | −3.61% | −3.86% | 17/24 |

The largest CPU increase among the eight other controls was 0.46%.
Baseline-to-baseline variation on 16-word refill was 0.68% CPU and
0.90% elapsed. This is a local screening result. It cannot establish
a general gain from changing cache invalidation alone.

## Earlier trial held for slower refills

The [first patch](initial/split.patch) changed only the constructor.
Its [16-ID construction](initial/paired.csv.gz) fell from 59.33 to
44.84 ns, with 615 versus 391 instructions. All other ID controls
matched base on instructions. Short timing runs flagged reads, a push
and [two refills](initial/fixed.json). Neither read nor push exceeded
1% extra CPU or elapsed time in the [longer check](initial/controls.json).
The 16-word refill took 2.24% more CPU and 2.36% more elapsed time in
the short run. It still took 1.69% more CPU and **2.47% more elapsed
time** in the longer run, losing 18/24 blocks on both clocks. The two
baseline runs differed by 0.45% on elapsed time. This result motivated
the change to cache invalidation.

The initial timing capture overlapped a local link. The affected samples
were discarded and repeated with [identical binaries](initial/paired.json)
after linking. Both trials used the same baseline executables.

## Replay

From the repository root, read both packets with Python 3.12 or reproduce
one trial on an idle Linux host. The `refill` argument applies the combined
patch. The `split` argument selects the earlier constructor alone.

```sh
d=docs/evidence/packed-split-20261216
bash "$d/replay.sh"
taskset -c 1 bash "$d/replay.sh" refill "$(mktemp -d)/fresh"
```

For a fresh run use Rust 1.100.0, Valgrind 3.24, cached dependencies
for `tests/proof/codec_benchmark` and the [protoc prerequisites](../packed-empty-20261212/README.md#replay).
The script builds a private archive at
[`141f243`](https://github.com/mingley/pure-protobuf/commit/141f2434e892f9ac433e24653ef02e51634e0c57)
then applies the patch there. Substitute an available CPU for 1.

The [driver](prep.sh) adds constant ranges to the existing
[generated consumer](../packed-construction-20261211/packed.rs).
Both builds use release thin LTO and one codegen unit with build
dependencies at opt-level 0. Each ID process validates peer bytes and
values, then warms up 2,048 iterations. [Raw pairs](paired.csv.gz)
alternate orders over 16 blocks. CPU and wall clocks use the same
executable as Callgrind, with 500 and 1,000 iterations for instruction
deltas measured inside `packed_window`. The separate counting build uses
2,000 iterations twice.

The [fixed32 cases](fixed.json) replace or refill a populated generated
field and write into reused storage. Each timed batch has 64 messages.
Full-loop instruction estimates subtract eight batches from 16 and include
verification. Longer checks use six times as many ID iterations and five
times as many refill batches.

The [binary hashes](paired.json) identify the builds used on CPU 1 of a
shared AMD EPYC 9V74 host. No cgroup throttling was recorded. Both
trials passed the [public tests](witness.sh) covering 76 storage and
71 runtime cases, including capacity retention and panic safety. The
[downstream alloc-only consumer](alloc.sh) compiled for
`thumbv7em-none-eabi` with the refined patch. It was not run on a device.
