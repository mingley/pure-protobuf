# Repeated bytes and the lifetime of the input

**Keep the current default.** At [`b0796d3`](https://github.com/mingley/pure-protobuf/commit/b0796d3396bc2a59c73a87e767397de6c6b795fe)
the default generated parser detaches small values from shared input.
The [one-byte optimization](../shared-byte-values-20261214/README.md)
needs no heap allocation per item. Two-byte values still cost one each.
If you process the entire message together, you can already try
[`Config::bytes`](../../../tests/proof/codegen_parity/bytes.md) for a field
like `.cases.Batch.chunks`. A single surviving slice may then keep the
whole input alive.

The table below compares those choices to an **unshipped trial** that
packs several payloads in one private buffer. Use Python 3.10+ at the
repository root to inspect the results. No Rust build is needed.

```sh
study=docs/evidence/detached-byte-runs-20261214
python3 -B "$study/runs.py" --summary
python3 -B "$study/runs.py" --selected --summary
python3 -B "$study/runs.py" --case sharebytespairafter32
python3 -B "$study/runs.py" --selected --case sharebytespairafter32 --swap
```

## What survives a small edit?

The [lifetime check](retain.rs.inc) parses a shared message with a 4 KiB
sibling. After clearing the sibling and all but the first list item,
it checks if the input owner has been released. It then replaces that
last item with an empty value and counts bytes returned to the allocator
during that replacement. Neither replacement path is allowed to allocate.
The live list capacity stays in the message. Released bytes include
allocation metadata requested by the libraries and exclude allocator
overhead. This is a narrow lifetime measurement, separate from peak RSS
or total bytes requested during parsing.

| Input, no clone | Default | Trial | Selected field | Prost `Bytes` |
| --- | ---: | ---: | ---: | ---: |
| 32 × 1 B | 0 | 0 | 4,272 | 4,272 |
| 32 × 2 B | 2 | 104 | 4,304 | 4,304 |
| 32 × 23 B | 23 | 776 | 4,976 | 4,976 |
| 2, 2,000 and 2,093 B | 2 | 4,135 | 8,248 | 8,248 |
| 2, 2,000 and 2,094 B | 2 | 2 | 8,248 | 8,248 |

The last two rows differ by **one byte**. The trial groups at least
three adjacent values when all are at least two bytes long and their
combined payload is below 4,096 bytes. It keeps the 4,095-byte buffer
and 40 bytes of metadata alive for the first two-byte value. Another
byte puts the run outside the trial and restores independent copies.
All three pbrs configurations round-tripped the fixtures against Prost.
The harness also checked edits after cloning, dropping the original,
a truncated final value and both sides of the 4 KiB boundary.
Cloning can affect the backing. In the 32 × 2 B default example with a
clone, clearing the last value released 26 bytes. See all 30 rows in
[default](base/retained.csv), [trial](bounded/retained.csv) and
[selected](selected/bounded/retained.csv).

## Why the trial stays out of the runtime

Hypothesis for generated parsing and first reads on shared input
(A3, A5 and A13) — copying only the payloads into a single allocation
should reduce allocation calls without holding the original frame.
The [trial patch](trial.patch) adds a running total and minimum width
to the existing scan. It fills a `BytesMut`, splitting off each payload
as it goes. The scratch runtime exposes `BytesMut` to that generated
parser. The production API and generator are unchanged.

On **32 × 2 B** followed by 4 KiB, the trial took 4 allocation requests
instead of 34 but requested 1,664 bytes instead of 1,624. Callgrind
instructions per parse fell from 17,266.5 to 7,581. Compare the
[original](base/sharebytespairafter32.svg) and
[trial](bounded/sharebytespairafter32.svg) profiles for 1,000 parses.
Dropping the repeated vector went from 4.58 to 1.25 million instructions.
`BytesMut::split_to` took 1.47 million. Both linked consumers grew by
2,304 bytes of `.text`.

The [dev-loop rule](../../plan/world-class/README.md#scoreboard)
rejects the trial. Instructions grew by 4.14% for empty items, 3.16%
for one-byte items and 2.10% on borrowed two-byte input, above the
1% limit. Even where allocation calls fell, requested bytes grew by
40 per grouped run. Short runs with four 23-byte values were slower
in every CPU assignment.

## How the public option compares

These **dev-loop** ratios divide the named comparator's parse time
by the candidate's parse time. Values above one favor the candidate.
The two linked binaries ran on CPUs 4 and 1 and then swapped CPUs.
Ranges span those four observations. Each row includes dropping the
message and a 4 KiB sibling after the repeated field. Both peers
receive the same input type. Prost 0.14.4 uses `Bytes` for both fields.
The [selected configuration](selected.sh) changes only the repeated
field in pbrs. It uses the unmodified generator at the pinned revision.

| Candidate and values | Default CPU | Default elapsed | Prost CPU | Prost elapsed |
| --- | ---: | ---: | ---: | ---: |
| Trial, 4 × 2 B | 0.948–1.004 | 0.948–1.007 | 0.740–0.787 | 0.740–0.786 |
| Trial, 32 × 2 B | 1.805–1.863 | 1.806–1.866 | 1.200–1.240 | 1.201–1.240 |
| Trial, 128 × 2 B | 2.007–2.067 | 2.007–2.069 | 1.264–1.318 | 1.264–1.316 |
| Selected, 4 × 2 B | 1.244–1.278 | 1.246–1.281 | 0.988–1.015 | 0.988–1.014 |
| Selected, 32 × 2 B | 3.210–3.344 | 3.250–3.382 | 2.167–2.239 | 2.176–2.247 |
| Selected, 128 × 2 B | 3.851–3.916 | 3.829–3.933 | 2.421–2.463 | 2.423–2.468 |
| Selected, 32 × 23 B | 3.265–3.328 | 3.271–3.332 | 2.164–2.227 | 2.167–2.232 |
| Selected, 32 × 2 B, borrowed | 1.306–1.334 | 1.305–1.330 | 1.909–1.943 | 1.906–1.950 |

**Shared versus borrowed.** With 32 two-byte values and shared input,
the [selected parser](selected/bounded/sharebytespairafter32.svg)
requested 1,048 bytes in two calls. Prost requested 1,920 in four.
With a borrowed slice the default requested 5,840 in three calls.
The selected parser requested 5,224 in 35 calls and used 26.77% more
instructions, despite taking less time. An allocation count alone
cannot predict the faster choice. With only two shared 4,095-byte
values, selected pbrs still took longer than Prost (Prost / pbrs
elapsed 0.842–0.912).

**First read and warm output.** Reading includes parsing, touching the
length and first byte of every value, then dropping the message. For
the selected shared 32 × 2 B case, p50/p99 pairs were 380/411, 371/531,
380/410 and 370/421 ns, versus 741/791, 741/911, 741/921 and 751/811
for Prost in the same binaries. The trial had a read p99 as high as
861 ns. Warm writes cycle through 512 prepared messages, reusing a
cleared output vector. Selected write p50 was 160 ns across all four
observations and p99 ranged from 171 to 220 ns. Each pair combines two
4,096-call histograms and includes the clock cost (20/31 ns). Only
selected read and write cases have individual timing samples.

**Next experiment.** Check whether a short, known run can reserve its
exact list capacity. Four-item capacity for a fresh two-item run is
worth isolating. Include a second merge and a later append, where
spare capacity could avoid a reallocation. Preserve independent copies
and compare both input types. The 3× per-operation goal remains open.

## Reproduce on Linux

Run from a checkout with `b0796d3396bc2a59c73a87e767397de6c6b795fe`
in history. This run used Rust 1.100.0, `protoc` 35.1, Python 3,
GNU sed and Valgrind 3.24.0 on an AMD EPYC 9V74 x86-64 VM. Choose
two allowed CPU IDs and swap them in the second timing pass. These
commands build the existing proof consumer in scratch. Apply the patch
**only to the archived copy**. [The selection script](selected.sh)
reverses it and checks both files against the starting commit before
building the public configuration. The shared runner calls each
candidate `bounded` in its own directory.

```bash
study="$PWD/docs/evidence/detached-byte-runs-20261214"
work=$(mktemp -d)
(
  set -eu
  cd "$work"
  bash "$study/build.sh" base
  bash "$study/profile.sh" base
  bash "$study/retain.sh" base
  (cd src && git apply "$study/trial.patch")
  bash "$study/build.sh" bounded
  bash "$study/retain.sh" bounded
  bash "$study/profile.sh" bounded
  python3 -B "$study/runs.py" --collect 4 1
  python3 -B "$study/runs.py" --swap --collect 1 4
  bash "$study/selected.sh"
  (
    cd selected
    bash "$study/profile.sh" bounded
    python3 -B "$study/runs.py" --collect 4 1
    python3 -B "$study/runs.py" --swap --collect 1 4
  )
  python3 -B "$study/runs.py" --results . --summary
  python3 -B "$study/runs.py" --results . --selected --summary
  size -A {base,bounded,selected/bounded}/{field,mirror}/field.time | grep -E 'field.time|^\.text'
)
```

- [The fixture](build.sh) reuses the [same generated consumer](../repeated-reservation-20261214/batch.rs.inc).
  `pair`, `short` and `medium` use 2, 23 and 127 bytes per item.
  `vary` cycles 0, 3, 1 and 128. `below` and `limit` test 4,095 and
  4,096 bytes. `before` and `after` locate the 4 KiB sibling relative
  to the run. `only` omits it. `share` clones an existing `Bytes` and
  `slice` passes a borrowed slice. The number is the count of items.
- [The timing runner](../repeated-reservation-20261214/time_runs.py)
  warms up 2,048 operations before measuring 4,096, or 1,024 for
  256-item runs. It randomizes all four variants in 16 blocks per
  assignment and reverses adjacent orders. The [report](runs.py)
  checks both links, matching binary hashes, allocation scaling and
  sample counts. It computes median paired ratios and uses the faster
  of both Prost controls per comparison.
- [Profiles](profile.sh) measure instructions in `packed_window`. The
  runner subtracts counts for 500 from 1,000 operations and divides by
  500. A separate counting build measures allocation and growth requests,
  including the full new size on reallocation. The [lifetime probe](retain.sh)
  alone counts deallocations. It uses `Bytes::from_owner` with a weak
  reference to the input allocation to verify when its owner drops.

The trial ships no runtime changes. Withdraw this comparison if the
input ownership, decoded values, profile windows or retention checks
stop matching. This exercise does not qualify gRPC endpoints, reflection,
the Google-generated kernel or a crate release.
