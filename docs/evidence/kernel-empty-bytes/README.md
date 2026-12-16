# Empty byte values and packed integers in Google-generated Rust messages

**UK-07k · local comparison · December 16, 2026.** Parsing 1,024 empty
byte values dropped from **1,048 allocation requests to 15**. That input
ran **3.67–3.74× faster than C upb**. The packed int64 case ran
**1.30× faster**. Both are local kernel results for specific inputs.
C upb still led every measured nonempty byte and string workload.

[Baseline `574b01d`](https://github.com/mingley/pure-protobuf/commit/574b01d915c824591d25639a51a794d9dba575d5) · [Decoder `b0aa4ac`](https://github.com/mingley/pure-protobuf/commit/b0aa4ac8f543dcbbb5c347433bc76ea19c314771) · [Previous measurements](../kernel-byte-runs/README.md)

Both builds use the `574b01d` source tree. The candidate substitutes
only `src/runtime/decode.rs` from `b0aa4ac`. This isolates the kernel
from the unrelated [native packed buffer change](https://github.com/mingley/pure-protobuf/commit/68e6b1380b94834a4db0e820e4013f2251af6fa5)
in `src/packed.rs`.

## Fresh parse and drop

Each Rust process calls [`Batch::parse`](../kernel-packed-decode/read.rs)
through the generated API. The [C upb 35.1 peer](../kernel-packed-decode/read.c)
uses the same descriptor. Both check required fields, pass the message to
an optimization barrier, and release it. Times are median process CPU ns
per operation. Ratios are medians within blocks of four processes in the
[full run](bytes/timing.jsonl) and [repeat](bytes/focus/timing.jsonl).
Each case uses all 24 orderings of two baseline Rust runs, the candidate
and C upb. A ratio above 1 favors the candidate.

| Repeated bytes | Stock Rust | Candidate | C upb | Stock / candidate | C / candidate |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 × 0 B | 147 | 128 | 57 | 1.150× / 1.158× | 0.448× / 0.461× |
| 16 × 0 B | 516 | 230 | 316 | 2.267× / 2.267× | 1.353× / 1.363× |
| 1,024 × 0 B | 32,195 | 4,113 | 15,382 | 7.732× / 7.772× | 3.739× / 3.674× |
| 1 × 8 B | 158 | 157 | 57 | 1.015× / 1.001× | 0.367× / 0.372× |
| 8 × 8 B | 437 | 433 | 183 | 1.002× / 0.995× | 0.424× / 0.433× |
| 32 × 8 B | 1,310 | 1,324 | 588 | 1.004× / 1.031× | 0.450× / 0.454× |
| 256 × 8 B | 15,842 | 15,772 | 4,062 | 1.017× / 1.026× | 0.260× / 0.265× |
| 8 × 12 B strings | 505 | 504 | 231 | 1.006× / 0.978× | 0.465× / 0.460× |

Each row above contains real field occurrences. The `empty` control
has no fields. The 1,024-value workload crossed the 2× target against C
in 47 of 48 process blocks. Nonempty byte and string controls varied
in both directions. For example, the [longer run](bytes/controls/timing.jsonl)
measured 0.979× and 0.983× against stock for 16 and 32 eight-byte
values, despite unchanged allocation counts.

## Ownership and memory

A zero-length value has no payload allocation. The previous kernel
still allocated a separate boxed vector header per parsed value and
grew an arena list to own it. For repeated bytes and strings, the parser
points at one immutable, nonnull empty header. Each value keeps its own slot. Generated getters
return shared views. Replacing an element installs a new slot and
cannot modify another element. Header address no longer identifies
a unique empty occurrence. Maps and cloned fields still receive
owned headers. The optimization applies to parsing alone.

| Empty values | Requests before → after | Live requested bytes | Live usable bytes |
| --- | ---: | ---: | ---: |
| 1 | 9 → 7 | 483 → 427 | 552 → 488 |
| 16 | 28 → 9 | 1,131 → 619 | 1,200 → 680 |
| 1,024 | 1,048 → 15 | 49,515 → 16,747 | 49,664 → 16,808 |

[Parse and clone before](bytes/base.heap) · [After](bytes/fast.heap) · [Meter](../kernel-byte-headers/heap.rs)

In all 37 cases the meter checks for zero live bytes after drop.
For 64 children, each with a single empty value, live glibc usable
bytes fell from [25,520](donor/base.heap) to [23,432](donor/fast.heap).
All 36 nonempty donor cases matched their baseline allocation and
retention counters. The earlier [header pair](../kernel-byte-headers/README.md)
retained more memory when joining such messages.

For 1,024 empty values, Callgrind instructions fell by 83.5%
([before](base.svg), [after](fast.svg)). Nonempty byte and string
cases added at most 0.26% instructions. Allocation counters matched
across all 72 packed inputs. The [generated probe](empty.rs)
checks repeated and map views, iteration, clone, take, merge, arena
fusion, mutation, clear, and reserialization after dropping the source.

## Packed integers

The same decoder handles packed numbers. It now chooses the conversion
for each integer type before entering the loop. The varint reader still
handles mixed byte lengths and malformed input. This cut instructions
by 29.4% in the mixed-width int64 case ([before](varint-base.svg),
[after](varint-fast.svg)) and 6.5% on the list beginning with −1.
The [full run](ordinary/timing.jsonl), [repeat](ordinary/focus/timing.jsonl)
and [longer controls](ordinary/controls/timing.jsonl) keep this
workload separate from the byte cases above.

| Packed input | Stock Rust | Candidate | C upb | Stock / candidate | C / candidate |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mixed-width int64 | 495 | 344 | 449 | 1.442× | 1.297× |
| Int64 beginning with −1 | 200 | 183 | 95 | 1.089× | 0.522× |
| 256 fixed64 | 227 | 226 | 102 | 1.005× | 0.446× |
| 256 booleans | 237 | 234 | 556 | 1.005× | 2.370× |
| Mixed numeric fields | 1,467 | 1,460 | 1,032 | 1.015× | 0.695× |

Mixed-width int64 won 24/24 comparisons against each peer in the
main run. The longer test returned 1.442× against stock and 1.302×
against C. Booleans already led C before this change.

The mixed numeric input used 256 values in each fixed-width field.
It reached 1.015× and 1.011× against stock in the main runs, then
0.993× and [0.980×](ordinary/additional/timing.jsonl) at four times
the batch size. See the [individual fixed-width controls](ordinary/wide/timing.jsonl).
The no-field input reached just 0.976× and 0.969× in the main runs.
With [three times the batch size](ordinary/short/timing.jsonl) it
measured 0.996×. The 32-float case moved from 0.972× to 0.994×.
The isolated 256-float case measured 0.965× with 8 wins in 24
blocks, then [0.992× with 10 wins](ordinary/repeat/timing.jsonl).
We cannot rule out small regressions. The main and focused boolean
runs cleared 2× C in 48 of 48 pairs. Counting the longer control
too gives 71 of 72, the basis for [target coverage](../../benchmarks/README.md#target-coverage).

The [additional probes](generated.sh) compare generated getter and wire
behavior on both builds. They cover seven [numeric types](../kernel-packed-decode/varint/numbers.rs),
including malformed merges and nonminimal booleans. A [closed enum](closed.rs)
checks retention of unknown numbers wider than 32 bits.

### Earlier experiments

Four versions stayed out of the runtime. The first shared empty
headers in [the arena](held/owned.patch). The packed int64 control
took more CPU ([0.922×, then 0.906×](held/owned.jsonl)).
The next [distinguished borrowed inputs](held/borrowed.patch) and
recovered that loss. A mixed numeric case remained slower across
four screens ([0.977× in the last one](held/borrowed.jsonl)).
A [repeated-only change](held/repeated.patch) had the original int64
slowdown again ([0.906× and 0.937×](held/repeated.jsonl)).
The last [attempt](held/typed.patch) improved packed int64 but
[slowed a mixed numeric control](held/typed.jsonl). The helper
in the current packet keeps that dispatch separate from the
common decoder.

The root cause of those timing changes is unresolved. Each patch is
relative to the baseline above. The linked records retain all 24
process orders of each affected control.

## Compatibility on the combined revision

We tested the directly checked-out source at `b0aa4ac` including the
native packed writer. The [native testee](conformance.json) passed all
5,631 binary and JSON cases plus 909 text cases on each of three runs.
All 248 tests passed across the [19 upstream Rust suites and one local
suite](../../../scripts/test-rust-out-shared.sh), with seven documented
exclusions. Both merge tests passed Miri with strict provenance under
Stacked Borrows and Tree Borrows on the isolated decoder.

The [Google-generated testee](rust-out.json) still fails one recommended
UTF-8 extension case and skips 2,796 binary and JSON cases plus 909
text cases on the required passes. Repeating the [comparison to official
Rust/C upb](../kernel-byte-runs/conformance.md#compare-to-official-rustc-upb)
matched all 6,540 named response categories and eight extension controls.
The strict result remains a failure. Use the same pinned reference builds.
The SHA-256 of this run's `conformance-rust-out` binary was
`5e6b326e00aaf49f946ce57c66f0523ac09db01f09053e630388ab403f3cd923`.

```sh
bash scripts/conformance.sh
PROTOC="$PWD/target/conformance-build/protoc" bash scripts/test-rust-out-shared.sh --offline
bash scripts/conformance.sh --testee rust-out   # expected exit 1
```

## Replay

Use the [pinned setup](../kernel-packed-decode/README.md#reproduce)
from the repository root. The run used CPU 3 on a shared Linux x86-64
AMD EPYC 9V74 host with glibc 2.41. No extra cgroup
throttling occurred during these captures.

```sh
d=docs/evidence/kernel-empty-bytes
python3 -B "$d/check.py"
python3 -B docs/evidence/kernel-byte-headers/bytes_timing.py "$d/bytes"
python3 -B "$d/repeat.py" --focus "$d/bytes/focus"
cargo test -p pbrs --offline --no-default-features --test upb_kernel
bash "$d/replay.sh" --check
```

The [replay](replay.sh) stages the measured production source and the
[additional probe](empty.proto) in a temporary directory. Use
`--prepare` to stage inputs only. To repeat the CPU runs, set
`CPU` to a quiet core and omit `--check`.
