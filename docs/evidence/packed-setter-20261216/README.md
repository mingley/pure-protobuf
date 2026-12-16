# Building small packed fields in place

**PK-14p · local measurements · December 16, 2026.** Creating a generated
`Ids`, calling `set_ids(0..16)`, and dropping it took **31.82 ns** after
the [change](in-place.patch), down from 45.23 ns on
[`5114f45`](https://github.com/mingley/pure-protobuf/commit/5114f45e34e3da019bd1f9854f70205154fe3b8c).
Prost 0.14.4 still leads at 8.54 ns. The median paired speedup over base
was **1.426×**, bringing this caller to **0.265× Prost**.
The larger survey needs a fresh run.

| Setter | Base / new CPU ns | Prost ns | Base / new instructions | Paired speedup | CPU wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 ID | 43.85 / 29.78 | 8.63 | 353 / 342 | 1.448× | 16/16 |
| 16 IDs, constant range | 45.23 / 31.82 | 8.54 | 391 / 380 | 1.426× | 15/16 |
| 16 IDs, runtime count | 47.54 / 32.68 | 11.05 | 392 / 381 | 1.458× | 15/16 |
| 256 IDs, constant range | 94.28 / 81.45 | 54.67 | 1,286 / 1,275 | 1.135× | 15/16 |

Both peers receive ranges with identical values. The table shows
median process CPU times from 16 alternating blocks. Speedups are
medians of ratios within each block.

## The stack copy

The [previous change](../packed-split-20261216/README.md) removed the
temporary `Repeated` allocation from this optimized caller. The remaining
setter creates the vector and a 104-byte `PackedInner`. Compare the
[base](base.svg) and [trial](new.svg) profiles. Per iteration,
`PackedInner::from_values` fell from 71 to 60 instructions including
allocation. The new code initializes a private default box and installs
the vector directly. In this build, the 104-byte stack temporary and its
copy to the heap disappear. Both builds reserve the same heap storage.

To inspect the generated executable after replay, run in the fresh
measurement directory on Linux x86-64.

```sh
for arm in base new; do
    objdump -Cd "$arm.time" |
        sed -n '/^.*<<pbrs::packed::PackedInner<pbrs::packed::VarintI64>>::from_values>:/,/ret/p'
done
```

The [counting build](paired.csv.gz) makes allocation requests observable.
It still reports three calls and 256 bytes for the 16-ID setter versus
one call and 128 bytes for Prost. Allocation counts and requested bytes
matched base on all 17 ID workloads. Stack traffic can vary by compiler
and architecture.

## Controls

A [longer check](controls.json) rotates all six orders of two runs of the
base executable and one candidate. Each of 24 blocks compares the new
time with the mean of both baseline runs. CPU fell by 32.16% at one ID,
29.46% at 16 constant IDs and 32.03% at 16 runtime IDs. The first won
24/24 blocks, the other two 23/24. Among the ten other cases, the
largest CPU increase was 0.80% on the 256-word fixed32 refill. Elapsed
time rose 0.996% there before rounding in the table. None of the [six fixed32 cases](fixed.json)
increased instruction count. The short comparison flagged 1.6% extra CPU
for the 256-ID parse and two-segment parse. The longer comparison showed
0.53% and 2.62% less CPU respectively. The two baseline runs differed by
2.90% on the segmented parse, too much noise to infer a speedup there.

The empty setter took 1.96% more CPU in the short comparison. Both
builds used 64 instructions and no allocations. A [24-block repeat](empty/controls.json)
on the same binaries found 0.48% less CPU and 0.75% less elapsed time.
The two baseline runs differed by 0.18% on CPU. The change leaves the
empty branch alone. The fixed32 move at 256 words took 0.63% more CPU
and 1.21% more elapsed time, the largest increases on that separate
short screen. No cgroup throttling was recorded.

### Fixed32 rechecks

The [move repeat](move/controls.json) and [refill samples](controls.json)
each contain 24 blocks with 7,000 batches of 64 messages per process.
A1 and A2 are runs of the identical baseline binary in balanced order.
B uses the new runtime. Times are medians in ns per update and write.
The final columns show median within-block changes, comparing A2 to A1
and B to the mean of A1 and A2. Each pair lists CPU then elapsed time.

| Operation | CPU ns A1 / A2 / B | Elapsed ns A1 / A2 / B | A2 vs A1 | B vs mean |
| --- | ---: | ---: | ---: | ---: |
| Move 16 | 82.69 / 82.44 / 82.28 | 79.96 / 79.67 / 79.30 | 0.00% / −0.09% | −2.53% / −2.57% |
| Move 256 | 100.37 / 100.24 / 99.46 | 97.23 / 97.12 / 96.36 | −0.82% / −0.81% | −0.88% / −0.94% |
| Refill 16 | 71.34 / 70.94 / 71.40 | 68.54 / 68.15 / 68.71 | 0.00% / −0.01% | +0.33% / +0.51% |
| Refill 256 | 91.48 / 90.62 / 91.40 | 88.44 / 87.49 / 88.31 | −0.60% / −0.81% | +0.80% / +1.00% |

Moving 256 words won 17/24 blocks on both clocks. The short slowdown
did not recur. The difference is about as large as the variation between
identical baselines, so the result gives little evidence of a speedup.

## Replay

From the repository root, read the saved data with Python 3.12 or run
the second command on an idle Linux host. Pick an available CPU.

```sh
d=docs/evidence/packed-setter-20261216
bash "$d/replay.sh"
taskset -c 1 bash "$d/replay.sh" "$(mktemp -d)/fresh"
```

The [script](replay.sh) reuses the [generated consumer, clocks and fixed32 controls](../packed-split-20261216/README.md#replay)
with the [patch](in-place.patch) applied only to the candidate.
Fresh runs require the same cached dependencies and protoc. Instructions
for ID workloads use the delta between 500 and 1,000 iterations inside
`packed_window`, after verifying peer equivalence and warming up.
Both executables use release thin LTO, one codegen unit and build
dependencies at opt-level 0. The [binary hashes](paired.json) identify
the builds tested on CPU 1 of a shared AMD EPYC 9V74 running Linux
x86-64 with Rust 1.100.0 and Valgrind 3.24. The [public tests](../packed-split-20261216/witness.sh)
passed all 76 storage and 71 runtime cases with the candidate. The
[alloc-only consumer](../packed-split-20261216/alloc.sh) compiled for
`thumbv7em-none-eabi`. It was not run on a device.
