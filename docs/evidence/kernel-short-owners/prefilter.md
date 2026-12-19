# Counting edited headers before resolving byte ranges

[Every case](prefilter/tables.md) · [CPU samples](prefilter/timing.csv.gz)
· [Heap](prefilter/heap.csv.gz) · [Checks](prefilter/checks.txt)
· [Versions](prefilter/versions.txt) · [Allocator verification](validation.md)

**Keep all three candidates disabled.** Counting tags reduced the sparse
clone penalty. A single edit in 1,024 distinct values still slowed the
clone from 1,399.9 to 1,734.0 ns on glibc and from 1,293.6 to 1,799.8 ns
on jemalloc. With half edited, counting tags beat both Rust controls in
all eight blocks and C in seven on each allocator.

## First clone results

The first three ratios divide each experiment's own baseline process CPU
by that candidate's CPU within the same block. The final ratio and wins
compare C with the header-counting arm. Values are medians of the paired
ratios. Each experiment uses separate timing samples.

| Allocator and case | Gather all | Bounded | Count tags | C / count tags | Wins vs C |
|---|---:|---:|---:|---:|---:|
| glibc · 1,024 distinct, first | 0.180× | 0.338× | 0.812× | 4.201× | 8/8 |
| glibc · 1,024 distinct, half | 4.689× | 4.477× | 4.316× | 1.101× | 7/8 |
| glibc · 8 distinct, half | 1.731× | 1.568× | 1.613× | 0.576× | 0/8 |
| glibc · varied UTF-8, first | 0.134× | 0.313× | 0.694× | 4.685× | 8/8 |
| glibc · all empty, half | 2.341× | 0.753× | 0.710× | 1.121× | 8/8 |
| jemalloc · 1,024 distinct, first | 0.158× | 0.320× | 0.734× | 4.223× | 8/8 |
| jemalloc · 1,024 distinct, half | 3.168× | 2.946× | 2.873× | 1.075× | 7/8 |
| jemalloc · 8 distinct, half | 1.694× | 1.652× | 1.610× | 0.595× | 0/8 |
| jemalloc · varied UTF-8, first | 0.133× | 0.299× | 0.716× | 4.749× | 8/8 |
| jemalloc · all empty, half | 2.291× | 0.748× | 0.723× | 1.148× | 8/8 |

Of 30 first-clone cases, 25 beat C in every glibc block and 24 in every
jemalloc block. The edited singleton and all three edited eight-value
clones lost every block on both allocators. Direct C again won all 208
parse-and-edit comparisons. Empty half-edited reclones reached just
0.579× and 0.581× baseline.

All three native and strict-provenance Miri tests passed. The 51 input
checks matched both Rust builds and C. The 3,264 heap observations
matched the bounded run byte for byte. They include requested and
usable sizes, peak, clear and drop. Clustered edits near the cutoff
and independent hardware remain untested.

## Decision rule

The [bounded copy](bounded.md) checks the payload lengths even when the
result cannot fit its budget. The [third patch](prefilter.patch) first
counts `FieldKind::Bytes` tags under the array's existing shared read
guard. It never borrows the mutable edit-owner list. Counting the entire
slice makes the decision independent of where the edits cluster.

Let *H* be this count, *n* the slot count, *R* the size of a range and
*V* the size of a vector header. An eligible mixture must satisfy
`(n − H) × R < H × V`. This is necessary because empty and null values
can inflate *H*. On x86-64 the fast rejection is `H ≤ floor(n / 4)`.
All-header arrays use the original header-only constructor. Other arrays
still undergo both [exact bounds](bounded.md) before copying.

## Reproduce

Replay the saved results from the repository root using
`python3 -B docs/evidence/kernel-short-owners/report.py docs/evidence/kernel-short-owners/prefilter`.
The Compact column denotes the header-counting candidate.

Follow [the second build](bounded.md#reproduce) with a fresh `second`
path. Keep the same source export from the first run. Add this command
immediately after applying `bounded.patch`.

```bash
patch --batch --fuzz=0 -d "$second/source" -p1 < "$d/prefilter.patch"
```

Include `sha256sum "$d/prefilter.patch"` with the other hashes. Keep the
same generated code, inputs, two baseline invocations, FASTTABLE, CPU,
allocator settings and measurement orders. Compare the ratios within
each run. The two candidate binaries were timed in separate runs.
