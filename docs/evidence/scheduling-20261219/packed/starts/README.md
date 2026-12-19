# Locating the starts of mixed uint32 values

[Baseline](https://github.com/mingley/pure-protobuf/commit/9561e10120e3a81f6d4b37bf705421830df9aaa3) · [Trial patch](trial.patch) · [All 72 cases](cases.md) · [Width controls](controls.md) · [Repeated reads](visits.md)

A full read of 256 shuffled uint32 values fell from 2,096 to 675 CPU ns.
All eight blocks beat the previous decoder and Prost 0.14.4. This
result covers parsing, reading every generated value and dropping the
message. One- and eight-value fields still lost to Prost.

| Full read | Before ns | Trial ns | Prost ns | Before/trial | Wins | Prost/trial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed × 1 | 28.8 | 27.6 | 21.9 | 1.037× | 7/8 | 0.797× |
| Fixed × 8 | 89.0 | 88.2 | 62.6 | 1.013× | 8/8 | 0.709× |
| Fixed × 256 | 794.9 | 696.7 | 871.6 | 1.151× | 8/8 | 1.260× |
| Shuffled × 8 | 103.4 | 96.7 | 68.9 | 1.076× | 7/8 | 0.721× |
| Shuffled × 16 | 147.6 | 115.6 | 135.7 | 1.273× | 8/8 | 1.175× |
| Shuffled × 256 | 2,096.1 | 675.2 | 1,906.6 | 3.104× | 8/8 | 2.827× |

Of 24 inputs, five reads, five parses and eight round trips slowed by
paired median. Ten reads lost to Prost. The largest control loss on
reads was `packed_256` at 0.958× before (one win). Shuffled uint64
round trips lost all eight at 0.970×. Those inputs use other codecs.
Rebuilding can change code layout. In the [independent controls](controls.md) the shuffled uint64
round trip split 6/12 at 1.000×. The `packed_256` read lost 11/12 at
0.942×. The shuffled 256-value uint32 improvement repeated at 3.056×
(12/12), but each mixed prefix followed by one-, two- or five-byte
values lost all 12 blocks. Their ratios were 0.765×, 0.748× and 0.885×. No eight-value input takes the new path.

The [follow-up trials](groups/) use capacity to skip the mixed probe
and try combining adjacent windows. Both were tested separately.

## Check the tail first

The [second patch](tail.patch) inspects the last 32 bytes of fields at
least 128 bytes long. If the mask lacks either two adjacent continuation
bits or two adjacent terminators, it leaves the whole field to the
ordinary decoder. This predicts whether there is enough mixed work.
It never skips validation. The same baseline binaries ran again against
the rebuilt trial. These are separate runs.

| Case | Before/trial | Wins | Prost/trial |
| --- | ---: | ---: | ---: |
| Shuffled uint32 × 16 | 1.276× | 7/8 | 1.202× |
| Shuffled uint32 × 256 | 3.076× | 8/8 | 2.809× |
| Ascending int64 × 256 | 0.951× | 0/8 | 2.964× |
| All one-byte values | 0.970× | 1/12 | 4.212× |
| Mixed then one byte | 1.019× | 11/12 | 3.282× |
| Mixed then two bytes | 1.007× | 7/12 | 3.180× |
| Mixed then five bytes | 1.010× | 10/12 | 2.011× |
| Shuffled uint32 × 256, control build | 3.082× | 12/12 | 2.860× |
| Ascending int64 × 256, control build | 0.956× | 3/12 | 3.442× |

[Full matrix](tail/cases.md) · [Separate controls](tail/controls.md) · [Repeated reads](tail/visits.md) · [Allocation checks](tail/counts.csv) · [All samples](tail/)

Seven reads, seven parses and ten round trips slowed relative to
Before. Ten reads still lost to Prost. The three large losses on
uniform tails went away. Keep both patches disabled. The separate
`Ids` message contains ascending int64 values, and its full read
lost in all four comparisons. The trial still misses one-byte and
short-field controls.

## Instruction alignment

The [proof harness](../../../../../tests/proof/codec_benchmark/src/main.rs)
sums the decoded int64 values in a loop. In all six original binaries,
the [loop bytes](layout/offsets.csv) match. The baseline loop starts
35 bytes into a 64-byte line. Both trials start 51 bytes in and split
the second vector load across the boundary. This survived the rebuild
that changed the fixtures.

A [separate repeat](layout/controls.md) requested 64-byte function
alignment in the final proof crate on both sides. [The checker](layout.py)
found both loops at offset 51. Ascending int64 reached 0.977× Before
(4/12) and uniform one-byte reads reached 0.962× (3/12). Shuffled
uint32 × 256 reached 3.097× Before (12/12). This change affects other
code addresses too. Equalizing the loop offset did not eliminate the
loss or establish its cause. Keep the [layout samples](layout/controls.csv)
separate from ordinary release results.

## Algorithm

[Vectorized VByte Decoding](https://arxiv.org/abs/1503.07387) gathers
continuation flags across a chunk. [Stream VByte](https://arxiv.org/abs/1709.08990)
separates control bytes from data on the wire. Protobuf interleaves
the flags with data. The trial reconstructs a temporary bit mask from
32 or 64 bytes when reading a field into an empty, reserved vector.
Each clear flag ends a value. Shift the ends left by one and set bit
zero to mark every start. Extract the lowest start, clear it and repeat
once per end. Any unfinished value begins the next window.

Seven lookahead bytes allow an eight-byte load even at the last start.
The trial masks out later bytes before collecting the payload bits.
It falls back at a value boundary on five consecutive continuation bits,
insufficient reserved space or a window lacking either a one-byte value
or a value at least three bytes long. If the suffix could exceed the
initial vector capacity, it can redo earlier work to preserve the
ordinary decoder's allocation behavior. The trial adds no unsafe code.

## Method and replay

Shared AMD EPYC 9V74, Linux x86-64, CPU 3, Rust 1.100.0, release with
ThinLTO and one codegen unit. [Fixed](packed.csv) and
[shuffled](shuffled.csv) inputs use eight paired blocks. Each shuffled
sample cycles through 128 permutations. Wins compare with Before.
Ratios are medians of block ratios. [Separate allocation runs](counts.csv)
use 1,024 iterations per input and operation. Wire hashes and checksums
matched across all three builds. Allocation calls and requested bytes
matched Before throughout. The [visit driver](visits.csv) separately
tests one, two and eight traversals of eight-value fields.

The [control fixture](controls.patch) changes only benchmark inputs.
A separate pair of builds uses the same compiler settings. Twelve
blocks cover all six orders twice. Width names refer to encoded bytes.
A prefix in a mixed case is 32 values, followed by 224 of the second
kind. One-two and one-five alternate widths. The final cases repeat
the original fixtures. [Raw samples](controls.csv) include every block.

The first trial passed 307 library and 84 repeated-storage tests.
The tail check added one more library test. All 308 passed, along with
the same 84 storage tests. Both scalar
differential campaigns found no disagreement on 565,793 inputs each.
Strict library Clippy and the allocation-only ARM check passed.

```bash
d=docs/evidence/scheduling-20261219/packed/starts
python3 -B "$d/verify.py"
export PBRS_BENCH_LOCK=/tmp/pbrs-bench.lock
bash "$d/replay.sh"
# Use the absolute Results directory printed by replay.sh as $run.
bash "$d/controls.sh" "$run"
bash "$d/tail.sh" "$run"
bash "$d/layout.sh" "$run"  # x86-64 with GNU binutils
src=$(mktemp -d)
git worktree add --detach "$src" 9561e10120e3a81f6d4b37bf705421830df9aaa3
git -C "$src" apply "$PWD/$d/trial.patch"
# To check the second trial, apply tail.patch on top before running the tests.
# git -C "$src" apply "$PWD/$d/tail.patch"
(
  cd "$src"
  PBRS_VARINT_BULK_N=500000 cargo test --locked -p pbrs --lib --test repeated_storage -- --test-threads=1
  cargo clippy --locked -p pbrs --lib -- -D warnings
  cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi --lib
)
```
