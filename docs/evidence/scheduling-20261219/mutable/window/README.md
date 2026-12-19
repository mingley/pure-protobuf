# Reusing a verified frame for short byte runs

**Disabled.** At 56871d01 two operations requested fewer allocations.
The targeted editable parse improved 4%, but eight request and response
clone operations dropped below 0.70× the original speed. Across 280
cases, 31 fell below 0.95× and 22 lost every block.

[Trial](window.patch) · [All workloads](tables.md) · [Times](raw.csv.gz) ·
[Requests](alloc.csv) · [Versions](versions.txt) · [Executables](binaries.sha256)

## What changed

The editable parser ordinarily copies each short repeated string run
into independent storage. For canonical, verified frames of at most
1 KiB, the trial shares an immutable frame with short runs. It records
up to three ends in one byte each. Larger runs, multi-byte lengths and
noncanonical inputs keep the existing decoder. Fixed runs that fit
inline still use inline storage. One surviving window can keep up to
1 KiB of frame data live after an edit.

For `gm2_typical`, six separate run allocations account for 360 bytes.
The parse still needs the frame, field slots, message and array nodes,
overflow storage and other vectors. Both C upb builds use arena blocks.
An allocation request count does not measure the number of live objects.

| Per editable parse | Before | Trial | FASTTABLE | C upb |
| --- | ---: | ---: | ---: | ---: |
| Requests | 30 | 24 | 3 | 3 |
| Requested bytes | 4,344 | 3,984 | 2,464 | 2,464 |
| CPU ns | 2,289.2 | 2,211.5 | 613.1 | 1,133.5 |

Only `parse_tree` and `parse_eq` on this record changed their request
counts. [Live bytes](held.csv) for 128 editable GM2 records fell from
592,608 to 546,528. All other held values matched. Every drop returned
to zero. The ten-block comparison uses median CPU ns per operation,
including drop. Ratios are medians of paired times.

| Work | Before | Trial | Before/trial | Wins |
| --- | ---: | ---: | ---: | ---: |
| Editable parse, typical GM2 | 2,289.2 | 2,211.5 | 1.04× | 9/10 |
| Parse and compare, typical GM2 | 3,124.7 | 3,056.8 | 1.02× | 10/10 |
| Editable parse, tiny request | 80.2 | 85.3 | 0.94× | 0/10 |
| Clone, typical request | 4.6 | 13.0 | 0.35× | 0/10 |
| Clone, typical response | 4.7 | 12.9 | 0.35× | 0/10 |

The trial led Before on 129 of 280 paired medians, FASTTABLE on 231,
C upb on 236 and Google Rust upb on 267. It lost every editable parse
to both C peers. The relative cost of cloning changed even though these
immutable clones do not enter the new editable decoder.

## Clone code generation

On these binaries the two gRPC clone implementations called
`Frame::clone` out of line only in the trial. The original writes shared
frame fields directly into the result. The trial copies a temporary
owner from the stack. Stack reservation rose from 120 to 184 bytes.
The typical shared path still took one reference increment and one
decrement, with no allocation. The tiny inline controls also slowed.
GoogleMessage2 retained its inlined clone. The new storage case changes
the derived clone for `Frame::Repeated` even when a particular record
takes a different branch. The disassembly alone cannot establish which
instructions caused the slowdown.

A [control](isolate/clone.patch) at 3a71eac1 moved `ByteRun::clone` out
of line, keeping `Frame::clone` inside the gRPC functions. Removing the
call to `Frame::clone` did not recover the time. Typical request clone
took 12.7 ns against 4.6 ns and the typical response took 12.4 ns against
4.7 ns. Both lost 10/10 blocks. The [control](isolate/tables.md) led Before
on only 100/280 cases, with 78 below 0.95×. It improved the GM2 editable
parse by 4% in nine blocks. [Requests](isolate/alloc.csv) and
[held bytes](isolate/held.csv) reproduced both original reductions.
[Samples](isolate/raw.csv.gz) · [Hashes](isolate/binaries.sha256)

```sh
for arm in base current; do
  nm -C "$out/bin/records-$arm" | grep -E '(SimpleRequest|SimpleResponse|Frame) as core::clone::Clone'
  objdump -Cd "$out/bin/records-$arm" > "$out/$arm.asm"
done
```

## Reproduce

Start with the [kernel prerequisites](../../../../benchmarks/running.md).
The base and trial used separate Cargo targets and the same frozen
Google and C executables. Use CPU 3 or a free equivalent.

```bash
base=ecf6fdfa24abab2c805ef4d3a816c98c2093a40a
d="$PWD/docs/evidence/scheduling-20261219/mutable/window"
out=$(mktemp -d)
git worktree add --detach "$out/src" "$base"
(
  cd "$out/src"
  git apply "$d/window.patch"
  # For the second build only, also run git apply "$d/isolate/clone.patch"
  cargo test --locked -p pbrs --no-default-features --lib --test repeated_storage --test upb_kernel
  bash bench/kernel.sh "$out/tests" --test
  BUILD_ONLY=1 bash bench/kernel.sh "$out/bin" "$base"
  taskset -c 3 python3 -B bench/kernel/compare.py "$out/bin"
  taskset -c 3 python3 -B docs/evidence/upload-20261219/held.py "$out/bin"
)
python3 -B bench/tables.py kernel "$d/raw.csv.gz" --cases
```

All 337 core and storage tests and 28 generated tests passed. The
generated tests also passed in release. Strict Clippy and nine focused
Miri tests with strict provenance passed, including fallback boundaries,
owner release and edits. The x86-64 layout checks bound `ByteRun` at
24 bytes, `ArrayItems` at 48 and its owner at 64.
