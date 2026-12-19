# Cloning edited repeated bytes and strings

This experiment runs only in an exported source tree. The [patch](mixed.patch)
is disabled. It adds no public fields or dependencies.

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

Use Linux x86-64, Rust 1.100.0, nightly Miri, protoc 35.1, GCC 14.2,
CMake, Python 3.11+, glibc and jemalloc. Set `JEMALLOC` to an alternate
library path if needed. The build exports `6d02173e`, uses its locked
kernel harness, and adds a generated parent for ownership tests. It
builds C upb FASTTABLE from the pinned Google source. An optional third
build argument accepts its prebuilt `libfast.a` from `bench/kernel.sh`.
The captured build used this option.

Run from the repository root with a fresh output path. Use an available
CPU and exclude concurrent timings and builds during measurements.

```bash
set -euo pipefail
d=docs/evidence/kernel-short-owners
out=$(mktemp -d)/owners
cpu=3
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
only in native tests. The Miri run uses strict provenance with leak
checks enabled. It excludes the clock, C peer and allocator hooks.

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
