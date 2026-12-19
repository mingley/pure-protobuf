# First edit and mutable access

## Results

The [first edit trial](edit.md) kept one shared immutable header for
empty bytes and initialized private slots before publishing them.
The [second trial](slot.md) also installed verified fields directly in
a fresh root. One-element edits fell from four allocation requests to
two and from 156.4 to 138.9 ns. FASTTABLE took 44.3 ns. The combined
changes led the baseline in 17 of 18 edits and five of ten mutable
parses. FASTTABLE won all ten mutable parses.

[Replacing a value](replacements.md) with 1, 8 or 128 bytes still took
six allocation requests on a singleton. The combined trials led the
baseline by paired median on 14 of 16 replacements. Replacing the first
of 1,024 unique values with 8 or 128 bytes trailed by less than 1%.

The independent [unwind fix](drop.md) kept allocation requests and
requested bytes unchanged in all 16 cases. Ten paired medians improved.
Its lowest ratio was 0.981× for a one-byte replacement in 1,024 unique
values. See the [Miri and test record](checks.json) and the [separate
isolated leak checks](../README.md#panicking-byte-owners).

## Replay

Start from 81f6bf09. The first run compares ordinary generated bindings
with the edit patch. The second also includes direct installation in
verified single-field trees. All runs use the same generated inputs and
the same C and Google Rust executables as the 3d7b081a kernel comparison.
The kernel, generator and harness sources are unchanged between those
two revisions. Each native build compiled in the same source directory.
The replay uses separate Cargo targets as an additional rebuild check.

The measured operations include destruction. CPU ns/op use 256 timed
batches after 16 warmups on CPU 3. Each role appears twice in every
position across balanced blocks. Columns report median CPU time.
Ratios and wins come from unrounded pairs within each block. Allocation
counts and requested bytes come from separate binaries. Generated Rust
can reuse one emptied arena per thread. C upb creates an arena per call.

| Directory | Blocks | current | Other Rust candidates |
| --- | ---: | --- | --- |
| edit | 10 | edit.patch | — |
| slot | 12 | edit.patch then slot.patch | edit uses edit.patch alone |
| replacements | 10 | edit.patch then slot.patch | drop-test uses fix.patch alone |

The 18 edit cases replace the first value with an empty byte string.
The 10 mutable parses ask for an editable tree. A fixture lookup in
the original scratch harness stopped before starting the first run's
10 mutable parses. They ran separately with the corrected absolute path
and the same binaries and blocked order. All samples are included.

The replacement controls use those same inputs with 0, 1, 8 or 128
replacement bytes. The generated Rust mutator consumes a slice of static
storage through the usual owning conversion. FASTTABLE static borrows
a process-lifetime buffer. FASTTABLE copy duplicates nonempty data into
each new message arena. All arms check the full edited encoding before
timing. The fix alone releases a temporary buffer if an external byte
owner panics. Successful edits produce a separate timing control for it.

From the repository root with protoc 35.1, Rust, GCC, CMake and one
unused CPU, select a new absolute output directory.

```sh
data=docs/evidence/scheduling-20261219/mutable
out=$(mktemp -d)/results
bash "$data/replay.sh" "$out" 3
python3 -B "$data/report.py" "$data/edit"
python3 -B "$data/report.py" "$data/slot" --joint
python3 -B "$data/report.py" "$data/slot" --joint --candidate edit
python3 -B "$data/report.py" "$data/replacements" --replacements
python3 -B "$data/report.py" "$data/replacements" --replacements --candidate drop-test
```
