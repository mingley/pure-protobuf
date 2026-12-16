# Parsing two packed int64 fields

**December 16, 2026 · PK-14t · local dev-loop · both experiments held**

Reserving space for two small runs together saved two requests and
96 bytes per parse. Both versions still trailed Prost on this input and
slowed other operations. The [published numbers](../../benchmarks/README.md)
keep the existing implementation.

| Two runs of 8 IDs | Previous Rust ns | Trial ns | Prost 0.14.4 ns | Instructions before → after | Longer trial CPU | Control that slowed |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| [Inline](inline/candidate.patch) | 135.79 | 99.62 | 92.83 | 2,142 → 1,393 | −26.87% | First write of 16 IDs +3.32% |
| [Separate helper](outlined/candidate.patch) | 137.05 | 99.23 | 96.08 | 2,142 → 1,388 | −26.74% | Parse and sum 256 IDs +5.05% |

Each run holds 0 through 7. The generated consumer parses both runs
from one slice and drops the result. Each trial won 16/16 short and
24/24 long pairs against the previous Rust build. The [base](base.svg),
[inline](inline/new.svg) and [helper](outlined/new.svg) profiles show the
change in `append_validated`. For two short single-byte runs the first
merge can reserve the capacity that scalar pushes would reach. Requests
went from five to three and requested bytes from 368 to 272. The
[inline](inline/new-cost.json) and [helper](outlined/new-cost.json)
counts for the other 21 operations match the [original](inline/base-cost.json).

## Separating setup from the operation

The existing consumer checks a split message before timing **every**
operation. That check changed the heap state for an unrelated append.
With the inline trial, append instructions went from 2,625 to 2,767.
[Changing glibc's cache](control.txt) reversed the sign with two entries
and tied with caching disabled. Moving the same verification into a
separate process gave 2,707 in both binaries at the default setting.
The replay checks each binary before collecting any timing.

Times are medians of 16 blocks, alternating order within pairs. Prost ran
in each binary. Even its unchanged parse of 256 IDs varied from 659 to
764 ns between the original and helper builds. Treat differences outside
the modified path with caution. Longer samples use six times the operations,
with two launches of the original and one trial in all six orders. The
last columns compare the trial to the mean of both original launches per
block. Hold both changes until the 1% control limit holds across builds.
A useful next check is a dedicated generated merge consumer with an
unchanged control executable and both slice and shared input.

[Inline samples](inline/times.csv.gz) · [Long runs](inline/controls.json) ·
[Remaining controls](inline/recheck/controls.json) · [Helper samples](outlined/times.csv.gz) ·
[Long runs](outlined/controls.json) · [Remaining controls](outlined/recheck/controls.json)

## Replay

Start in the repository root. The first command checks all 22 operations
offline. Rebuilding from [`b4c4ea1`](https://github.com/mingley/pure-protobuf/commit/b4c4ea10127cd63f580805c17abc98e2726a3b96)
uses the [generated consumer prerequisites](../packed-first-write-20261216/README.md)
including Rust 1.100.0, protoc 35.1, cached locked dependencies, Linux
and Valgrind. CPU 2 was used locally. Use a new output directory.

```bash
d=docs/evidence/packed-short-20261216
bash "$d/replay.sh"
CPU=2 bash "$d/replay.sh" "$(mktemp -d)/trial"
```
