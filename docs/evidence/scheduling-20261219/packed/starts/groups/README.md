# Combining adjacent varint runs

Shared Linux x86-64 host · AMD EPYC 9V74 · Rust 1.100.0 · dev-loop

The [tail check](../#check-the-tail-first) still lost on uniform
one-byte input and ascending int64. Both experiments here skip the
mixed-width probe when the destination already has at least one slot
per input byte. They keep the start mask for mixed uint32.

* [One and two bytes](trial.patch) combines adjacent 16-byte windows
  of the same width. The run stops at the destination's spare capacity.
  If the first window needs more space, it grows the vector for that
  window alone. The change affects the shared varint decoder.
* [One byte only](single.patch) restores the original two-byte loop.
  The extra test checks suffixes of 31, 32 and 33 bytes after a 64-byte
  mixed prefix fills a 32-slot vector. The fast path consumes 64, 64
  and zero bytes respectively. Each complete decode matches the
  values and final capacity of the ordinary loop.

## Full reads

These are separate comparisons against the same baseline binaries.
Ratios divide baseline CPU time by trial CPU time within each block,
then take the median. Wins are against baseline. The width controls
use a separate build with twelve blocks. Each of the 72 main cases
uses eight blocks.

| Control | One and two | Wins | One only | Wins |
| --- | ---: | ---: | ---: | ---: |
| All one byte | 1.113× | 10/12 | 1.099× | 12/12 |
| All two bytes | 0.760× | 0/12 | 0.986× | 2/12 |
| Mixed then one byte | 1.017× | 10/12 | 0.955× | 0/12 |
| Mixed then two bytes | 0.831× | 0/12 | 0.963× | 0/12 |
| Mixed then five bytes | 0.992× | 4/12 | 0.983× | 2/12 |
| Shuffled uint32 × 256 | 3.056× | 12/12 | 3.039× | 12/12 |
| Ascending int64 × 256 | 0.925× | 0/12 | 0.979× | 0/12 |

Restoring the original two-byte loop removed most of the uniform
two-byte loss. Both transitions into a narrow run still lost all
twelve blocks in that version. The eight-value shuffled control
reached only 0.740× and 0.727× Prost respectively. Both patches
remain disabled.

In the main matrix, shuffled uint32 × 256 won every pair in both
versions at 3.02× and 3.04× baseline. The one-byte revision still
lost every pair on packed uint64 × 256, at 0.950×. For each operation
the following counts use the unrounded median ratio of each of 24
cases. Ratios just below one count as losses even if they round to one.

| Slower than peer | Full read | Owned parse | Round trip |
| --- | ---: | ---: | ---: |
| One and two vs baseline | 7 | 15 | 7 |
| One only vs baseline | 10 | 12 | 7 |
| One and two vs Prost | 10 | 3 | 3 |
| One only vs Prost | 10 | 3 | 3 |

| Trial | All cases | Width controls | Repeat reads | Allocations | Tests |
| --- | --- | --- | --- | --- | --- |
| One and two | [72 cases](cases.md) | [23 inputs](controls.md) | [Visits](visits.md) | [Requests](counts.csv) | [Log](tests.log.gz) |
| One only | [72 cases](single/cases.md) | [23 inputs](single/controls.md) | [Visits](single/visits.md) | [Requests](single/counts.csv) | [Log](single/tests.log.gz) |

Both trials matched all wire hashes, checksums, allocation calls and
requested bytes against the baseline. Each passed its scalar comparison
on 565,793 inputs, 84 storage tests, strict Clippy and the allocation-only
ARM check. Library tests passed for both versions, 309 then 310.

## Replay

Use the [parent instructions](../#method-and-replay) through `controls.sh`
to build the baseline. The driver applies `../trial.patch` and
`../tail.patch` before the local patches. Use that same order for the
library tests, including `single.patch` only for the second version.

```bash
d=docs/evidence/scheduling-20261219/packed/starts
bash "$d/tail.sh" "$run" groups
bash "$d/tail.sh" "$run" single
python3 -B "$d/verify.py"
```
