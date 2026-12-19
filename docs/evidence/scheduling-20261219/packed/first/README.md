# The first read of a short packed field

[First patch](trial.patch) · [Shared mask](shared.patch) · [Replay](replay.sh) · [Earlier long runs](../starts/)

Both trials stay disabled. A short mixed field can contain one-byte
and multi-byte values in unpredictable order. Decoding from the start
positions helped shuffled reads. Fixed eight-value reads and several
width controls remain open.

## All comparisons

| Trial | Fixed and shuffled | Width controls | One, two and eight visits | Allocations | Tests |
| --- | --- | --- | --- | --- | --- |
| First | [72 cases](cases.md) | [12 blocks](controls.md) | [6 blocks](visits.md) | [Counts](counts.csv) | [Log](tests.log.gz) |
| Shared | [72 cases](shared/cases.md) | [12 blocks](shared/controls.md) | [6 blocks](shared/visits.md) | [Counts](shared/counts.csv) | [Log](shared/tests.log.gz) |

Each entry counts cases with a slower paired median out of 24. We use
the unrounded measurements, including small differences that may be
noise. Each comparison uses the same operation on both sides.

| Trial | Compared with | Parse losses | Full-read losses | Round-trip losses |
| --- | --- | ---: | ---: | ---: |
| First | Baseline | 11 | 4 | 13 |
| First | Prost | 3 | 10 | 3 |
| Shared | Baseline | 8 | 8 | 14 |
| Shared | Prost | 3 | 10 | 3 |

For `uint32`, the shared trial cut the fixed eight-value read from 92.6
to 85.4 ns. Prost took 64.0 ns. With eight shuffled values the trial
took 80.3 ns against 68.7 ns for Prost. At sixteen shuffled values
the trial beat both controls in the standard comparison, at 109.4 ns
against 150.2 and 139.1. Shuffled wide 256-value reads lost all eight
blocks against the baseline. Uniform one-byte values and ascending
`int64` each lost ten of twelve control blocks.

The separate visit driver changes the measured loop. Its single read
of shuffled `uint32` with eight values beat Prost 1.095×. The standard
driver measured 0.87× and the width control 0.959×. Keep all three
results visible. None establishes a general win for short reads.

## Why share the mask?

The [baseline profiles](profiles.json.gz) include initial and traced JSON,
sample counts and folded stacks. Of 608 fixed and 687 shuffled eight-value
`uint32` samples, bulk decoding accounted for 14.6% and 25.5% respectively.
Capacity calculation accounted for 6.7% and 7.1%. These are exploratory
gperftools profiles at 500 Hz with libgcc unwinding. The timing tables
use separate uninstrumented executions.

As in [Vectorized VByte Decoding](https://arxiv.org/abs/1503.07387),
the decoder gathers continuation bits across several bytes. The paper
uses table-driven byte shuffles. This trial keeps the wire layout and
computes offsets directly from the mask. Shifting
and inverting the mask gives potential starts. For mixed 16–64 byte runs
of signed or unsigned 32-bit integers, the trial walks set bits and
loads at most eight bytes from within the run. The final load shifts
a word ending at the input boundary. Only five seven-bit groups can
affect the low 32 bits. The decoder still checks termination and overflow
through the tenth byte. The existing path handles malformed input so
the valid prefix is preserved. Uniform runs and mixtures of just one-
and two-byte values retain the grouped decoder.

The [instruction listing](masks.txt) explains why source-level reuse
was insufficient. Static `pmovmskb` sites span multiple length branches.
Their count is not the number executed on a particular input.

| x86-64 release binary | Initializer bytes | Mask sites in initializer | Other sites |
| --- | ---: | ---: | --- |
| First (`new`) | 592 | 5 | 5 in the decoder called after allocation |
| [Forced inline](inline.patch) (`expanded`) | 1,309 | 10 | Both groups remain inside the initializer |
| Shared (`cache`) | 188 | 0 | 5 in one 1,129-byte helper before allocation |

The inline build was inspected without timing it. The shared patch
adds an experimental default method on `PackedCodec` for initializing
an empty cache. A single mask serves allocation and decoding there.
Raw decoding returns to the original path. This would extend a public
trait even though the method is hidden from the docs.

## Checks and reproduction

Both trials passed 305 library and 85 storage tests, strict library
Clippy and the allocation-only ARM check. Each differential campaign
checks 565,793 inputs against scalar decoding, plus boundary tests for
overlapping masks, ten-byte values and truncation. The storage test
checks allocation size, repeated reads and appends through the existing
spare capacity. Wire hashes and checksums matched Prost throughout.
Allocation calls and requested bytes matched the baseline in every
1,024-iteration comparison.

Use Linux x86-64, GNU binutils, Python 3.10+, Rust 1.100.0 and the
`thumbv7em-none-eabi` target. The capture used CPU 3 on a shared AMD
EPYC 9V74, ThinLTO, one codegen unit and Prost 0.14.4. Both experiments
used [6d02173e](https://github.com/mingley/pure-protobuf/commit/6d02173e8429da98837f8d8410b2c161e6b2b9ea)
as the baseline. [First hashes](binaries.sha256) and [shared hashes](shared/binaries.sha256)
identify the binaries. Each measurement was serialized. The two trials
ran in separate comparisons against the same baseline. The fixed and
shuffled drivers each take two samples per build in eight paired blocks.
Shuffled runs cycle through 128 permutations.

```sh
d=docs/evidence/scheduling-20261219/packed
python3 -B "$d/starts/verify.py"
CORE=3 bash "$d/first/replay.sh"
```
