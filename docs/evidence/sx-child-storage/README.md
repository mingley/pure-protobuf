# What does a boxed child cost?

**December 15, 2026 · PK-33m · local dev-loop · [Replay](#replay) · [Standard SX results](../sx-count-read/README.md#standard-sx-results)**

**Keep boxed children.** In a private build, storing `Leaf` inline cut
the median time to parse and read a dense `Large` by 10–12%. It saved
1,000 allocation requests. With the same records and no leaves it
retained **16,000 extra bytes**. Twelve of the 20 inputs exceeded the 1%
limit for growth in live memory. This disqualifies the change.

A separate [allocation trace](#why-eight-children-need-a-second-allocation)
found a second allocation in the shipping `Nested` parser.
It happens even when every leaf is absent.

## Where the space went

The [experiment](layout.rs) changes just `Branch.leaf` and `Record.where`
in a scratch copy of the generated consumer at
[`e35ed74`](https://github.com/mingley/pure-protobuf/commit/e35ed7475594ffa379ead97f5dac213046745e45).
The base uses `Option<Box<Leaf>>` and the trial uses `Option<Leaf>`.
Both enable `owned_message_fields(true)` and `safe_message_defaults(true)`.
Zeroed storage does not guarantee an absent inline child.
All [140 allocation and retention checks](stock.jsonl) matched the
original defaults with boxes. Timings below compare explicit defaults.

For slice input, each pair shows **boxed → inline**. Live bytes count
outstanding heap requests after parse. Requested bytes include the
full size of each replacement allocation. These exclude allocator overhead.

| Message | Present leaves | Requests | Requested bytes | Live bytes | Prost live bytes |
|---|---:|---:|---:|---:|---:|
| Nested | 10 | 15 → 5 | 2,104 → 2,232 | 1,544 → 1,560 | 472 |
| Nested | 1 | 6 → 5 | 1,888 → 2,232 | 1,328 → 1,560 | 472 |
| Nested | 0 | 5 → 5 | 1,864 → 2,232 | 1,304 → 1,560 | 472 |
| Large | 1,000 | 4,004 → 3,004 | 453,328 → 445,328 | 453,328 → 445,328 | 210,265 |
| Large | 100 | 3,104 → 3,004 | 428,440 → 442,040 | 428,440 → 442,040 | 210,265 |
| Large | 0 | 3,004 → 3,004 | 424,792 → 440,792 | 424,792 → 440,792 | 210,265 |

On this build [`size_of` in bytes](sizes.txt) gave `Leaf` 24, `Branch`
80 → 96, `RecordCold` 112 → 128, `Record` 48 and `Nested` 88. Every
record with a separately allocated `RecordCold` pays the extra 16 bytes.
Only a present leaf saves 24. With name, note and counts cleared too,
`Large` retained 104,024 bytes in both builds without leaves and
233,256 → 225,256 with all leaves. After reading every field of the
original `Large`, pbrs still held 482,128 → 474,128 vs 210,265 for Prost.

Across all 120 operations, requests dropped in 76 and rose in none.
Requested bytes rose in 56. Instructions fell in 90 and rose in 16,
each increase below 1%. Retaining only the first cloned child cost
more heap space in four controls. For example, the first record of
sparse `Large` on a slice went from 296 to 312 bytes.

## Why eight children need a second allocation

The first of eight consecutive `Branch` payloads in `Nested` is 21
bytes long with 153 bytes remaining. The [generated parser](../../../src/codegen/parse.rs)
estimates `1 + 153 / (21 + 4)`, or seven slots with integer division.
The eighth child grows the vector to 14. The [Massif trace](trace.txt)
matches the original allocation address to its reallocation in a single
parse and drop. The shipping and explicit boxed builds both went from
560 to 1,120 bytes. Inline storage went from 672 to 1,344 bytes.

Two singular branches and 14 reserved slots together cost 256 extra
bytes inline. Ten present leaves save 240 bytes. With absent leaves the
entire 256 bytes remain, increasing live memory by 19.6%.

**Next experiment, PK-33n.** Test whether a bounded check can prove a
small estimate will overflow before reserving a fresh vector. Count
only complete adjacent frames. Compare with the existing growth policy
on exact fits, split runs, malformed input, wide lengths, large siblings
and later appends. [Earlier limits](../repeated-child-sibling-20261214/README.md)
cost more instructions on split input.

## Time to parse and read every field

Median p50 across six shuffled orders with Prost 0.14.6 in the base
executable. The last column gives Callgrind instructions per operation.

| Message | Input | Boxed p50 | Inline p50 | Prost p50 | Instructions, boxed → inline |
|---|---|---:|---:|---:|---:|
| Nested | slice | 641 ns | 565.5 ns | 641 ns | 10,548 → 8,192 |
| Nested | shared | 927 ns | 851 ns | 731 ns | 12,324 → 9,938 |
| Large | slice | 282.9 µs | 257.9 µs | 278.0 µs | 4,012,893 → 3,663,773 |
| Large | shared | 290.5 µs | 262.8 µs | 286.3 µs | 4,024,879 → 3,689,392 |

[Small message profiles before](nested-base.svg) and [after](nested-trial.svg) ·
[Large message profiles before](large-base.svg) and [after](large-trial.svg)

Most savings came from parsing and dropping. For eight `Large` slice
reads, `parse_input` fell from 17.33 to 15.89 million instructions
(54.0% → 54.2% of the total) and `drop_glue` from 8.13 to 6.77 million
(25.3% → 23.1%). The traversal itself used 6.64 → 6.65 million.

The recheck ran a second copy of the base alongside both layouts in
all six orders twice. Each percentage is the median paired change vs
the first base. Lower is better. The last column shows how much the
same binary varied on p99.

| Case | CPU | p50 | Lower p50 | p99 | Base vs base p99 |
|---|---:|---:|---:|---:|---:|
| Nested slice parse and drop | −9.38% | −15.12% | 12/12 | −16.26% | 0.00% |
| Nested slice full read | −12.16% | −13.51% | 12/12 | −18.93% | +3.99% |
| Nested shared full read | −9.08% | −8.51% | 12/12 | −12.07% | +2.86% |
| Large slice parse and drop | −10.02% | −12.29% | 12/12 | +0.66% | +11.78% |
| Large slice full read | −10.57% | −10.16% | 12/12 | −8.16% | −27.91% |
| Large shared full read | −14.18% | −11.96% | 12/12 | −21.24% | +10.32% |
| Nested absent, slice parse and drop | −0.64% | −0.13% | 6/12 | +5.90% | 0.00% |
| Large sparse, slice full read | +0.93% | +1.37% | 3/12 | +23.75% | +17.83% |

Sparse `Large` slice full read initially showed −5.03% p50 in six
pairs. The reversal makes that result inconclusive. Dense `Large`
slice parse and drop initially showed +86.33% p99. The recheck and
base variation give little confidence in the size of any tail change.

## What ran

[The consumer](children.rs) uses generated APIs with slices and shared
`Bytes`. It checks presence, getters, setters, clear, clone after
parent drop, split child merges, empty follow-ups, truncated children,
mutation and canonical bytes. pbrs preserves an unknown inner field
that Prost drops. Separate reflection builds check dynamic presence
and encoding and add a recursive `Link` to a schema copy to check
that it stays boxed and round trips.

The 223-byte `Nested` and 114,754-byte `Large` each have absent,
empty-but-present and one-in-ten variants. Two more `Large` variants
clear the other auxiliary fields. Each has six operations per input.
`drop` parses and drops, `read` includes a full traversal, `cached`
times a second traversal alone, `keep` clones the first repeated child
and drops the parent then the child, `forward` parses and encodes, and
`edit` parses, reads, sets each leaf's `x` to −123 and encodes. Both
writes use fresh output. Shared inputs are prepared before timing.
Live measurements include creation of the shared owner and check that
the final drop releases all tracked bytes.

Each [timing row](times.jsonl) contains process CPU time and individual
wall-time p50 and p99 in ns, batch size one and sample count. Each
process measured 4,001 operations for `Nested`, 1,001 for `Large` or
201 for derived `Large` cases. The [recheck](repeat.jsonl) used 10,001
and 1,001 respectively. The [base](base.jsonl), [trial](trial.jsonl)
and [Prost](prost.jsonl) profiles start with 20 live measurements
then 120 totals for four counted calls and eight separately profiled
operations. [Binary hashes](hashes.txt) identify this capture.

## Replay

Run from the repository root with Python 3.10+.

```sh
d=docs/evidence/sx-child-storage
python3 -B "$d/compare.py"
python3 -B "$d/control.py"
```

### Collect fresh data

Start with [SX checkout and hash verification](../../../bench/sx/README.md#compare-the-rust-codecs)
through `sha256sum`. Our sandbox used [reconstructed inputs](../sx-codec/README.md#reproduce-and-interpret).
Verify them against a direct checkout before using the numbers externally.
The run used Linux on an AMD EPYC 9V74, CPU 0 for timings, Rust 1.100.0,
protoc 35.1, Python 3.12 and Valgrind 3.24. Run the following in Bash
with `SX_GRPC_DIR` set to an absolute path.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-child-storage"
work=$(mktemp -d)
git worktree add --detach "$work/src" e35ed7475594ffa379ead97f5dac213046745e45
export CARGO_TARGET_DIR="$work/target"
bash "$d/prepare.sh" "$work/tools"
(
    cd "$work/src"
    build="$work/tools/build.sh"
    EXES=time FLAGS=inline,observe bash "$build" "$work/observe-inline"
    EXES=time FLAGS=observe bash "$build" "$work/observe"
    bash "$build" "$work/base"
    FLAGS=inline bash "$build" "$work/trial"
    FLAGS=stock bash "$build" "$work/stock"
)
for role in base trial prost; do
    python3 -B "$d/compare.py" profile "$work" --role "$role"
done
for trace in "$work/"*.cg; do python3 -B "$work/tools/flame.py" "$trace"; done
python3 -B "$d/control.py" run "$work"
taskset -c 0 python3 -B "$d/compare.py" pair "$work"
taskset -c 0 python3 -B "$d/compare.py" repeat "$work"
python3 -B "$d/compare.py" replay "$work"
python3 -B "$d/trace.py" "$work" | cmp - "$d/trace.txt"
git worktree remove "$work/src"
```
