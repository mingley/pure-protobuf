# Cloning when every slot changed

The [first version](../README.md) kept early replacements as indices
after switching to the full slot array. It preserved values but prevented
the clone from collecting a fully edited array into a single owned run.

The [incremental patch](../owned.patch) requires a different slot for
each inline edit. A repeat assignment resumes ordinary header ownership.
When cloning, a header and an inline value with a matching owner are both
eligible for the existing compact layout. Any original index prevents
that optimization, keeping large untouched payloads shared.

[Primary table](tables.md) · [One to three positions](controls/tables.md)
· [Checks](checks.txt) · [Versions](versions.txt)

## Decision

**Keep this version disabled.** It restored the original allocation
counts for the fully edited clone of 1,024 eight-byte values. The clone
still reached just 0.857× baseline Rust on glibc and 0.856× on jemalloc.
A single edit retained the large speedup. Parsing and editing every
other value continued to lose to both Rust baselines and C.

| Allocator · edits to 1,024 distinct values | Operation | Base | Repeat | This arm | C | Wins vs Rust | Wins vs C |
|---|---|---:|---:|---:|---:|---:|---:|
| glibc · one | Clone | 1,443.7 | 1,396.1 | 132.9 | 7,564.9 | 8/8 | 8/8 |
| glibc · half | Parse + edit | 43,865.2 | 44,262.6 | 46,551.6 | 8,524.6 | 0/8 | 0/8 |
| glibc · half | Clone | 28,946.2 | 28,490.7 | 31,158.9 | 7,654.0 | 0/8 | 0/8 |
| glibc · all | Clone | 4,539.1 | 4,570.6 | 5,295.2 | 7,447.1 | 1/8 | 7/8 |
| jemalloc · one | Clone | 1,418.2 | 1,430.7 | 132.1 | 7,398.3 | 8/8 | 8/8 |
| jemalloc · half | Parse + edit | 31,253.4 | 31,679.3 | 32,302.5 | 8,499.5 | 0/8 | 0/8 |
| jemalloc · half | Clone | 19,347.5 | 19,733.6 | 19,677.8 | 7,285.6 | 1/8 | 0/8 |
| jemalloc · all | Clone | 4,541.6 | 4,746.9 | 5,336.8 | 7,552.3 | 0/8 | 8/8 |

The 51-input matrix produced 13 parse-and-edit cases per allocator.
C won **all 208** comparisons. Out of 30 first-clone cases, this arm
beat C in every block on 16 with each allocator. It beat both Rust
baselines in every block on just three with glibc and four with
jemalloc.

The additional controls show the cost of switching to a full array.
For two edits in `unique1024`, this arm took 624.8 and 661.5 ns to
parse, edit and drop. It beat the two Rust controls and C in every order
on both allocators. On the third edit it took 1,182.1 and 1,220.2 ns, with only
4/8 and 5/8 wins against both Rust controls. Even at two edits,
`unique8` lost to C by more than 2× and `long32` lost every pair.
All 15 cases per allocator remain in the boundary table.

All CPU entries are median process ns/op. Wins count the eight paired
orders and require beating both baseline executions for a Rust win.
The unchanged driver calls this candidate `compact`. Both matrices
compare the same four roles per allocator. The C binaries matched the
first arm byte for byte. The Rust baseline was rebuilt from the same
revision with different binary hashes, so cross-arm CPU differences
are descriptive. Only within-arm comparisons use paired samples.

## Ownership

The two candidate arms produced identical allocation traces for all 960
boundary records. Only 132 of the 3,264 original records changed between
arms. Each difference was a candidate sample at or after the first clone
of a fully edited input, spanning 11 inputs and both allocators.

| Distinct 8-byte values | Clone requests, base / first arm / this arm / C | Peak requested bytes, same order |
|---|---:|---:|
| Two edits in 1,024 | 9 / 2 / 2 / 6 | 44,032 / 11,024 / 11,024 / 104,808 |
| Half of 1,024 | 1,036 / 1,032 / 1,032 / 6 | 84,800 / 84,784 / 84,784 / 104,808 |
| All 1,024 | 4 / 2,057 / 4 / 6 | 84,672 / 125,744 / 84,664 / 104,808 |

One 512-byte edit in 32 slots still raised the peak by 112 bytes over
base Rust. Parsing and editing every other slot in `unique1024` required
1,544 requests against 1,548 in base Rust and eight C arena blocks.
The two inline records cannot eliminate per-value ownership costs for
the remaining 510 edits.

All 229 native runtime tests passed. The eight focused byte-run tests
and six generated ownership tests passed under strict-provenance Miri
with leak checks enabled. All six generated tests also passed natively.
The two Rust builds and C passed the 51 original fixtures and all
15 extra controls.

The [additional private test](../raw_owned.rs) verifies gathering of
edited values, rejection of untouched, out-of-range and foreign indices,
and clone validity after dropping the original array and payload header.
The native runtime run includes the unchanged test for one retained
header after assigning the same position twice.

## Reproduce

Use the [first version’s prerequisites](../README.md#reproduce) and a fresh
output directory under the same serialization policy. The [wrapper](../owned.sh)
applies `sparse.patch` followed by `owned.patch` in the export and stages
the combined private tests separately. The script accepts a prebuilt
`libfast.a` as its optional third argument. This capture reused the same
pinned archive on CPU 3 with two build jobs.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
s=$d/sparse
out=$(mktemp -d)/owned
cpu=3
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
bash scripts/fetch-protobuf.sh
bash "$s/owned.sh" "$out" "$PWD/third_party/protobuf"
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

Check the [timing](timing.csv.gz), [heap](heap.csv.gz),
[boundary timing](controls/timing.csv.gz) and [boundary heap](controls/heap.csv.gz)
samples without rebuilding.

```bash
d=docs/evidence/kernel-short-owners
s=$d/sparse
r=$s/owned
python3 -B "$s/counters.py" "$r"
cmp "$s/controls/heap.csv.gz" "$r/controls/heap.csv.gz"
python3 -B "$d/report.py" "$r" | sed '$d' | diff -u "$r/tables.md" -
python3 -B "$s/controls.py" "$r" --report | sed '$d' | diff -u "$r/controls/tables.md" -
```

The [allocation limits](../../validation.md) and [fixture limitations](../README.md#reproduce)
are unchanged. Miri covers Rust ownership, with no timing hooks, C calls
or allocator callbacks. Adjacent edits are tested for correctness only.
