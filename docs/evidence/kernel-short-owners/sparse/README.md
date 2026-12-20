# Sparse replacements in parsed bytes and strings

These [changes](sparse.patch) run only in an export of `353b28fc`.
The public repeated-field API is unchanged. **Keep this arm disabled.**

[Original matrix](tables.md) · [One to three positions](controls/tables.md)
· [Checks](checks.txt) · [Build hashes](versions.txt)

## Where it helps and where it fails

The first two short replacements in a parsed array use a fixed-size
record per replacement. For 1,024 distinct eight-byte values, editing
slot zero cut the glibc clone median from 1,395 to 146 ns. Editing
every slot increased it from 4,434 to 61,227 ns. The two inline records
blocked the existing clone path that combines all owned payloads.

| Allocator · edits to 1,024 distinct values | Operation | Base | Repeat | Sparse | C | Wins vs Rust | Wins vs C |
|---|---|---:|---:|---:|---:|---:|---:|
| glibc · one | Clone | 1,395.1 | 1,447.8 | 146.3 | 7,432.9 | 8/8 | 8/8 |
| glibc · half | Parse + edit | 43,011.6 | 43,081.8 | 44,768.0 | 8,400.0 | 0/8 | 0/8 |
| glibc · all | Clone | 4,433.5 | 4,379.7 | 61,227.0 | 7,279.0 | 0/8 | 0/8 |
| jemalloc · one | Clone | 1,285.3 | 1,292.8 | 141.8 | 7,413.3 | 8/8 | 8/8 |
| jemalloc · half | Parse + edit | 31,801.5 | 31,769.6 | 32,243.6 | 8,464.6 | 1/8 | 0/8 |
| jemalloc · all | Clone | 4,370.2 | 4,352.7 | 39,722.9 | 7,324.1 | 0/8 | 0/8 |

Each row uses one allocator for both Rust builds,
a second execution of the identical base binary and pinned C upb
FASTTABLE. Times are median process CPU ns/op over eight balanced orders.
The tables use the archived harness name `compact` for this arm.

C beat this arm in **all 208 parse-and-edit comparisons** on the original
matrix. Of 30 clone cases, only four on glibc and three on jemalloc
beat both Rust baselines in every block. The sparse arm beat C in all
eight blocks for 13 clone cases per allocator.

In the additional controls, parsing and editing two of 1,024 distinct
values took 671 ns on glibc and 660 ns on jemalloc. Both beat the two
baseline runs and C in all eight blocks. Three edits restored the cost
of constructing the full slot array. Wins against both Rust baselines
fell to 3/8 and 2/8. With only eight values, even two edits took
220 and 221 ns against C at 102 and 104 ns. The 512-byte replacement
controls also lost the paired median to C for each edit count.

## Lifetime cost

Requests in the first column span parsing and edits. Clone requests cover
just the next clone. Peak requested bytes cover the full trace, including
the second clone. Each cell lists base Rust, candidate Rust and C. The
counts and requested sizes agreed across both allocators.

| Distinct 8-byte values | Parse + edit requests | Clone requests | Peak requested bytes |
|---|---:|---:|---:|
| One edit in 1,024 | 8 / 4 / 8 | 7 / 2 / 6 | 43,968 / 11,024 / 104,808 |
| Two edits in 1,024 | 11 / 5 / 8 | 9 / 2 / 6 | 44,032 / 11,024 / 104,808 |
| Three edits in 1,024 | 14 / 10 / 8 | 11 / 7 / 6 | 44,096 / 44,080 / 104,808 |
| Half of 1,024 | 1,548 / 1,544 / 8 | 1,036 / 1,032 / 6 | 84,800 / 84,784 / 104,808 |
| All 1,024 | 3,085 / 3,081 / 8 | 4 / 2,057 / 6 | 84,672 / 125,744 / 104,808 |

The box also costs space when the replacement is too long to store inline.
For one 512-byte replacement in 32 slots, the candidate increased the
peak from 19,472 to 19,584 bytes. No requests were saved.

## Ownership and checks

A parsed array keeps its original byte run. The existing private box
can hold two published short values, a slot vector and a flag indicating
when slots are authoritative. The inline limit uses the existing
`InlineBytes` capacity, 14 bytes on this host. A third write, a longer
value, an append or raw slot access materializes the array. Original
indices and edited bytes remain addressable after promotion. A clone
rebinds the index owner to its own allocation. A sparse edit disables
raw wire forwarding and the untouched iterator. External owners drop
before publication so a panic cannot publish a partial edit.

The generated tests combine [three new cases](extra.rs) with the
[three original cases](../ownership.rs). All six passed natively and under strict-provenance
Miri. They exercise invalid UTF-8 in bytes, multibyte strings, bounds,
clearing, clone independence, moving a child into a fused arena, and
shared reads while another clone changes. All 51 original fixtures
and 15 boundary controls matched canonical bytes in both Rust builds
and C.

The private [raw checks](raw.rs) add adjacent edits at the beginning,
middle and end, held slices across materialization, owner rejection,
unwinding and storage size and alignment. The native runtime suite
passed 227 of 228 tests. All seven focused byte-run tests passed
under strict-provenance Miri with leak checks enabled.
The existing `compact_clone_survives_fusion_and_individual_replacement`
test in [layout/tests.rs](../../../../src/runtime/layout/tests.rs)
requires exactly one retained vector header after two assignments to
one slot. This arm kept two inline records and zero headers. The value,
neighbor and fusion assertions all passed. The test was left unchanged.

## Reproduce

Use the [original prerequisites and method](../README.md#reproduce).
The build below uses the locked kernel manifest at `353b28fc`, exports
its own tree and stages the [original driver](../driver.rs) with added
test cases. It accepts the original optional third build argument for
the pinned `libfast.a`. The captured run used that archive, protoc 35.1,
no extra Rust flags, and CPU 3 on a shared AMD EPYC 9V74 host on
December 20, 2026 UTC. A host-wide lock excluded other builds and timings
during measurements.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
s=$d/sparse
out=$(mktemp -d)/trial
cpu=3
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
bash scripts/fetch-protobuf.sh
bash "$s/build.sh" "$out" "$PWD/third_party/protobuf"
bash "$d/verify.sh" "$out"
bash "$d/verify.sh" "$out" miri
# The first arm must report the one header-count failure above.
if bash "$s/raw.sh" "$out" native > "$out/raw-native.log" 2>&1; then exit 1; fi
grep -F 'test result: FAILED. 227 passed; 1 failed' "$out/raw-native.log"
grep -F 'compact_clone_survives_fusion_and_individual_replacement ... FAILED' "$out/raw-native.log"
bash "$s/raw.sh" "$out" miri
for mode in check heap timing; do
    for driver in "$d/screen.py" "$s/controls.py"; do
        taskset -c "$cpu" python3 -B "$driver" "$out" "--$mode"
    done
done
python3 -B "$d/report.py" "$out"
python3 -B "$s/controls.py" "$out" --report
```

Rebuild both tables directly from the archived
[timings](timing.csv.gz), [heap](heap.csv.gz), [boundary timings](controls/timing.csv.gz)
and [boundary heap](controls/heap.csv.gz).

```bash
d=docs/evidence/kernel-short-owners
s=$d/sparse
python3 -B "$s/counters.py" "$s"
python3 -B "$d/report.py" "$s" | sed '$d' | diff -u "$s/tables.md" -
python3 -B "$s/controls.py" "$s" --report | sed '$d' | diff -u "$s/controls/tables.md" -
```

The [added schedule](controls.py) reuses the frozen binaries and tables.
Each input has one repeated field. To replace exactly `k` positions, the
driver starts at zero with stride `ceil(count / k)`. All replacements
change the value. Only the raw correctness tests exercise adjacent positions
in a large array. The timings cover neither repeated writes to one slot nor
nonuniform clusters.

Both matrices use the same [allocator checks](../validation.md).
The [counter audit](counters.py) also verifies identical full traces
for every shared one-edit case. The C
peer copies every nonempty replacement into the destination arena.
The meters omit allocator-internal transients, stack and process RSS.
Every final Rust sample held a 288-byte spare before worker exit and
C held zero. Miri excludes the allocator hooks and C. These observations
come from one release build per Rust arm on one host.
