# Cloning edited repeated bytes and strings

This experiment runs only in an exported source tree. The [patch](mixed.patch)
is disabled. It adds no public fields or dependencies.

[Every case](tables.md) · [Raw timings](timing.csv.gz) · [Heap trace](heap.csv.gz)
· [Checks](checks.txt) · [Versions](versions.txt) · [Bounded follow-up](bounded.md)
· [Counting headers](prefilter.md) · [Allocator verification](validation.md)
· [Allocator replay](allocator/) · [Sparse edits](sparse/) · [Fully edited arrays](sparse/owned/)

## Clone speed depends on edit density

Compacting a half-edited array of 1,024 distinct eight-byte values beat
both baseline runs and C in all eight blocks on each allocator. **After
only one edit it lost every block to all three controls.** Keep this
version disabled.

| Allocator and operation | Base ns | Repeat ns | Compact ns | C ns | C / compact | Wins vs C |
|---|---:|---:|---:|---:|---:|---:|
| glibc · one edit, clone | 1,418.3 | 1,484.0 | 7,976.8 | 7,354.1 | 0.928× | 0/8 |
| glibc · half edited, clone | 28,708.6 | 28,796.8 | 6,151.1 | 7,337.5 | 1.194× | 8/8 |
| glibc · half edited, reclone | 28,648.0 | 28,751.4 | 74.8 | 7,278.2 | 97.991× | 8/8 |
| jemalloc · one edit, clone | 1,307.5 | 1,283.6 | 8,254.0 | 7,432.1 | 0.909× | 0/8 |
| jemalloc · half edited, clone | 20,342.0 | 20,013.0 | 6,454.8 | 7,370.9 | 1.145× | 8/8 |
| jemalloc · half edited, reclone | 19,934.6 | 20,184.6 | 71.7 | 7,396.0 | 104.314× | 8/8 |

Across all 30 first-clone cases, 19 beat C in every glibc block and 21
in every jemalloc block. The eight-value half-edited clone reached just
0.611× and 0.626× C. Direct C won **all 208 parse-and-edit comparisons**.
The variable UTF-8 parse control slowed to 0.892× and 0.887× baseline
despite no intended change to parsing. The cause is unresolved. These
are single-host observations with one release build per Rust arm.

## Memory after editing every other slot

For 1,024 distinct eight-byte values, compacting avoids allocating a
payload and a stable vector header per edit. In this trace the first clone has
a cold destination arena. The second can reuse the dropped donor's empty arena.

| Measurement | Baseline | Compact | Direct C |
|---|---:|---:|---:|
| First clone requests | 1,036 | 4 | 6 |
| Second clone requests | 1,035 | 0 | 6 |
| Peak requested bytes | 84,800 | 64,192 | 104,808 |
| Peak usable bytes, glibc | 101,288 | 72,456 | 104,912 |
| Peak usable bytes, jemalloc | 95,104 | 70,400 | 113,920 |
| Live requested bytes after clear | 47,816 | 17,032 | 27,336 |
| Live requested bytes after drop | 288 | 288 | 0 |

The 288-byte Rust thread-local spare remained after drop across all 51
inputs on both allocators. For 32 values of 512 bytes each, compacting
**increased peak requested bytes** from 19,472 to 34,904 after one edit
and from 35,744 to 43,040 after 16 edits. The new clone copies original
values that already had storage in a shared run. Single edits also
raised the peak by 447 bytes for variable bytes and 649 for variable strings.

## Which clones still allocate?

[The earlier comparison](https://github.com/mingley/pure-protobuf/blob/8067f36a69ddea9bea7777248f72b3d6190ba044/docs/evidence/kernel-distinct-owners/README.md)
measured 1,032 requests to clone 1,024 distinct eight-byte values. The
[neighbor study](https://github.com/mingley/pure-protobuf/blob/8067f36a69ddea9bea7777248f72b3d6190ba044/docs/evidence/kernel-neighbor-copies/README.md)
also measured adjacent pairs. Since then, verified messages have gained
[wire sharing](../../../src/runtime/layout/owned.rs). The
[previous allocation table](../scheduling-20261219/mutable/transfer/full/alloc.csv)
records zero requests for each untouched `unique1024` clone.

A mutable repeated array follows a different path.

1. An [immutable run](../../../src/runtime/byte_run.rs) keeps its payloads
   alive. First mutation initializes slots containing checked indices.
2. A [setter](../../../src/runtime/array.rs) obtains an owned replacement
   before releasing its predecessor. `FieldKind::Bytes` points at a real,
   stable vector header or the static empty header. Clearing the repeated
   field releases edit storage. Clearing the enclosing message can leave
   allocations in its arena until drop.
3. A clone can already share an untouched run or gather an array made
   entirely of headers. For a mixture of indices and headers the
   [baseline](../../../src/runtime/layout.rs) rebinds indices and copies
   individual edited payloads into destination arena storage.
4. The experiment resolves each index against the borrowed source,
   checks the aggregate length, then copies all values to one immutable
   buffer with a range per slot. Canonical forwarding is disabled for
   this untagged run. The old clone handles null, incompatible, unresolved
   or oversized inputs. No input vector is borrowed as an owner.

Copying the unchanged values too can penalize a single edit or a long
outlier. Clear, donor drop, reclone and final drop are separate observations.

## Reproduce

Verify the two saved CSVs from the repository root. The saved Markdown
omits the final empty line emitted by the report.

```bash
d=docs/evidence/kernel-short-owners
python3 -B "$d/report.py" "$d" | sed '$d' | diff -u "$d/tables.md" -
```

Use Linux x86-64, Rust 1.100.0, nightly Miri, protoc 35.1, GCC 14.2,
CMake, Python 3.11+, glibc and jemalloc. Set `JEMALLOC` to an alternate
library path if needed. The build exports `6d02173e`, uses its locked
kernel harness, and adds a generated parent for ownership tests. It
builds C upb FASTTABLE from the pinned Google source. An optional third
build argument accepts its prebuilt `libfast.a` from `bench/kernel.sh`.
The captured build used this option, two build jobs, incremental compilation
disabled and no extra Rust flags. The Miri sysroot was prepared in advance.
On December 19, 2026, both allocator comparisons ran on CPU 3 under an
exclusive benchmark lock on a shared AMD EPYC 9V74 host.

Run from the repository root with a fresh output path. Use an available
CPU and exclude concurrent timings and builds during measurements.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
out=$(mktemp -d)/owners
cpu=3
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
bash scripts/fetch-protobuf.sh
bash "$d/build.sh" "$out" "$PWD/third_party/protobuf"
bash "$d/verify.sh" "$out"
bash "$d/verify.sh" "$out" miri
python3 -B "$d/screen.py" "$out" --check
taskset -c "$cpu" python3 -B "$d/screen.py" "$out" --heap
taskset -c "$cpu" python3 -B "$d/screen.py" "$out" --timing
python3 -B "$d/report.py" "$out"
```

[Ownership tests](ownership.rs) exercise edits, clone generations,
donor drops, a transfer via `take_from`, and child adoption into two
fresh parent arenas. Inputs include arbitrary byte payloads, multibyte
UTF-8 strings, every width from 0 to 17, the 127/128 length boundary,
malformed tails and out-of-range reads. The 16,383/16,384 case runs
only in native tests. All three ownership tests passed natively and
under strict-provenance Miri with leak checks enabled. The test builds
warned about two imports used only by the standalone binary.
Miri excludes the clock, C peer and allocator hooks.

## Measurement

[Fixtures](screen.py) use the exact pinned
[kernel generator](../../../bench/kernel/compare.py) plus cyclic values
and variable-width strings. The source differs at the selected slots,
except for empty payloads. Both peers copy replacements to restore
the original fixture before cloning. This keeps identical values, adjacent
pairs and distinct data comparable. `first` replaces slot zero, `half`
every other slot starting at zero, and `all` every slot. `none` leaves
the message untouched.

[Generated Rust](driver.rs) and [direct C](peer-owners.c) verify exact
wire bytes before timing. Parse includes drop. Edit includes parse,
replacement and drop. Clone starts from a live prepared donor. Reclone
starts from the first clone. Both include destruction of the new result.
C allocates nonempty replacements in the message's arena. Each role
runs in each position twice across eight balanced orders. Repeat runs
the identical baseline binary. Process CPU includes 256 batches after
16 warmups. Wall percentiles describe batches. Each allocator uses both
kernels and the repeat.

The separate [Rust meter](heap.rs) and C arena callback record cumulative
requests, current requested and usable bytes, and both high-water marks.
The trace follows parse, edits, clone, donor drop, reclone, first clone
drop, final clear and final drop. A new Rust worker starts with an empty
arena cache. Its last sample precedes thread exit and can include one
empty cached arena. The C callback tracks arena blocks. Usable sizes
come from `malloc_usable_size`. These figures exclude allocator-internal
transients during resize, stack usage and process-wide RSS. Allocation
cost is included in CPU timings. The traces do not isolate CPU time
inside the allocator.
