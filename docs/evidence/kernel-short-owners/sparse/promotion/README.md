# Expanding edited repeated bytes and strings

The [previous experiment](../owned/README.md) restored compact clones
after every slot changed. It also made the dense clone inspect the
kind of each slot in both passes. This [third patch](promotion.patch)
moves that work to the first mutation that needs a complete slot array.

[Original fixtures](tables.md) · [One to three writes](controls/tables.md)
· [Clusters and worker disposal](probes/README.md)
· [Checks](checks.txt) · [Versions](versions.txt)

## Decision

**Keep the patch disabled.** Fully edited clones of 1,024 distinct
eight-byte values reached 1.001× and 1.006× baseline Rust on glibc
and jemalloc. Winning four of eight blocks against both baseline runs
on each allocator is consistent with parity. The first clone after one
edit kept the speedup. Half-edited clones lost every block to both
Rust controls and C. C also won all 208 original parse-and-edit
comparisons.

Of 30 clone cases, promotion beat both base runs in every block in
five on glibc and three on jemalloc. It beat C in every block in 17
and 16 respectively. The [clustered tests](probes/README.md) also found expensive
dense edits and destruction.

| Allocator · edits to 1,024 distinct values | Operation | Base | Repeat | Promotion | C | Wins vs Rust | Wins vs C |
|---|---|---:|---:|---:|---:|---:|---:|
| glibc · one | Clone | 1,421.4 | 1,372.1 | 140.8 | 7,294.9 | 8/8 | 8/8 |
| glibc · half | Parse + edit | 42,407.1 | 42,258.4 | 44,564.2 | 8,456.1 | 0/8 | 0/8 |
| glibc · half | Clone | 28,720.6 | 28,688.4 | 31,085.2 | 7,299.6 | 0/8 | 0/8 |
| glibc · all | Clone | 4,437.3 | 4,464.0 | 4,489.0 | 7,540.4 | 4/8 | 8/8 |
| jemalloc · one | Clone | 1,295.7 | 1,315.0 | 144.1 | 7,290.2 | 8/8 | 8/8 |
| jemalloc · half | Parse + edit | 31,550.9 | 31,628.2 | 31,909.6 | 8,379.3 | 1/8 | 0/8 |
| jemalloc · half | Clone | 19,672.7 | 19,787.3 | 19,959.0 | 7,292.8 | 0/8 | 0/8 |
| jemalloc · all | Clone | 4,311.6 | 4,288.4 | 4,290.9 | 7,279.9 | 4/8 | 8/8 |

Each row reports median process CPU ns/message over eight balanced
orders. A Rust win requires beating both executions of the same
baseline binary. The published harness names the candidate `compact`.
The two original C executables have the same hashes as the last two
arms. Rust was rebuilt, so only within-run ratios are paired.

## Cost of changing representation

The first two distinct edits fit inline if each replacement is at most
14 bytes on this host. A third edit, overwriting one position, a longer
value or an append triggers expansion. The exclusive writer copies each
earlier short replacement into a retained vector header once. A dense
clone then uses the ordinary all-header path. Mixed arrays still share
the untouched run and deep-copy the edited payloads.

The [boundary controls](controls/tables.md) measured 646.9 ns on
glibc and 653.6 ns on jemalloc to parse, edit two of 1,024 distinct
values and drop. Each won all eight blocks against both Rust controls
and C. Three edits took 1,278.1 ns and 1,318.9 ns, winning just 2/8 and
0/8 blocks against both Rust controls.

On the third write, restoring both headers added four parse-and-edit
requests and four clone requests
relative to the [second arm](../owned/controls/tables.md). This table
uses 1,024 distinct eight-byte values. Each cell lists base Rust,
the second arm, promotion and C. Requests cover either parsing with
all edits or just the next clone. Peak requested bytes span the entire
two-clone lifetime.

| Positions | Parse + edit requests | Clone requests | Peak requested bytes |
|---|---:|---:|---:|
| Two | 11 / 5 / 5 / 8 | 9 / 2 / 2 / 6 | 44,032 / 11,024 / 11,024 / 104,808 |
| Three | 14 / 10 / 14 / 8 | 11 / 7 / 11 / 6 | 44,096 / 44,080 / 44,208 / 104,808 |
| Half | 1,548 / 1,544 / 1,548 / 8 | 1,036 / 1,032 / 1,036 / 6 | 84,800 / 84,784 / 84,912 / 104,808 |
| All | 3,085 / 3,081 / 3,085 / 8 | 4 / 4 / 4 / 6 | 84,672 / 84,664 / 84,728 / 104,808 |

Of 4,224 heap records, 364 differed from the second arm. The changes
were confined to the candidate at three writes, every other position
or every position. At one or two edits even the usable-byte counts
matched that arm. The 512-byte fallback still raised peak requested
storage by 112 bytes over base for one edit among 32 values.

For a nonempty byte slice, the [setter](../../../../../src/repeated.rs)
first constructs a [ProtoBytes](../../../../../src/string.rs) owner.
The dense [store](../../../../../src/runtime/collection.rs) detaches
the value into a vector and retains a boxed header. Normalizing the
first two edits leaves those costs in place for later edits. The
[allocator replay](../../allocator/README.md) measures allocation
requests separately from parsing and copying.

## Preservation of views

A raw read can materialize slots while another reader holds a slice
or an index. That path never borrows the header `RefCell`. It keeps
the two short records immutable and resolves their original indices.
A later writer cannot change the chosen representation. Clones rebind
the indices to their new owner. Only an exclusive generated writer
expanding an unpublished array can install retained headers. Prior
records stay at fixed addresses until the array is destroyed.

The [extra raw tests](raw.rs) exercise both orders of materialization,
the lifetime of a previously returned slice, header release and dense
gathering. [Generated checks](threads.rs) cover adjacent and spread
edits, adoption into another arena and disposal of independent and
fused generations on another thread. All 231 native runtime tests,
ten focused raw Miri tests and seven native and Miri generated tests
passed. Miri used strict provenance with leak checks enabled. It did
not run the C code, timing hooks or allocator meters.

## Reproduce

Use the [original prerequisites](../../README.md#reproduce). The [wrapper](build.sh)
exports `353b28fc` and applies `sparse.patch`, `owned.patch` and
`promotion.patch` in order. This run used the optional prebuilt
`libfast.a` argument from the pinned upb 35.1 FASTTABLE build, two
build jobs, no extra Rust flags, and CPU 3 on one shared AMD EPYC 9V74
host on December 20, 2026 UTC. An exclusive benchmark lock excluded
other builds and timings during measurement.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
s=$d/sparse
p=$s/promotion
out=$(mktemp -d)/promotion
cpu=3
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
bash scripts/fetch-protobuf.sh
bash "$p/build.sh" "$out" "$PWD/third_party/protobuf"
for mode in native miri; do
    bash "$d/verify.sh" "$out" "$mode"
    bash "$out-arm/sparse/raw.sh" "$out" "$mode"
done
for mode in check heap timing; do
    for driver in "$d/screen.py" "$s/controls.py"; do
        taskset -c "$cpu" python3 -B "$driver" "$out" "--$mode"
    done
done
python3 -B "$d/report.py" "$out"
python3 -B "$s/controls.py" "$out" --report
python3 -B "$s/counters.py" "$out"
```

Regenerate both tables from the saved [timings](timing.csv.gz),
[heap trace](heap.csv.gz), [boundary timings](controls/timing.csv.gz)
and [boundary trace](controls/heap.csv.gz). The [allocator limits](../../validation.md)
apply to both sets.

```bash
d=docs/evidence/kernel-short-owners
s=$d/sparse
p=$s/promotion
python3 -B "$s/counters.py" "$p"
python3 -B "$d/report.py" "$p" | sed '$d' | diff -u "$p/tables.md" -
python3 -B "$s/controls.py" "$p" --report | sed '$d' | diff -u "$p/controls/tables.md" -
```
