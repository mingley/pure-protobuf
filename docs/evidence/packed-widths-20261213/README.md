# Reading packed IDs that vary from one to ten bytes

**Keep the current decoder.** The [experiment](pair.patch) made a full
read of 256 mixed-width IDs about 3% faster locally. Prost still won that
case. Four controls ran more than 1% slower in two independent captures.
This page explains how to reproduce the decision and what to try next.

If your code uses the values, benchmark the **first read** as well as
parsing. In `readrange256` both generated consumers parse a fresh message
from the same borrowed slice, sum every `int64` with wrapping arithmetic
and drop the message. The driver checks all values in order and both
re-encoded messages before timing. A parse-only loop can skip decoding
the values until the first access.

## What takes time

The [input generator](../packed-wide-reads-20261211/inputs.patch)
puts 256 IDs into 1,388 payload bytes. The [width trace](widths.py)
predicts 83 calls to `decode_wide_pair` per read. The
[call counts](placement.json) confirm that total. In 74 windows both
IDs fit. Six more have a ten-byte second ID that needs its own check.
In the remaining three the pair exceeds 16 bytes.

The [baseline profile](groups/base-1000.svg) at
[`281bf08`](https://github.com/mingley/pure-protobuf/commit/281bf08f88b3d17f1728f8330368420cb41801be)
attributes 40.5% of simulated instructions to that helper. The
[trial](groups/trial-1000.svg) removes continuation bits from each
eight-byte half independently and reuses the first half for both IDs.

| Inclusive instructions per read in the grouped driver | Baseline | Trial |
| --- | ---: | ---: |
| Full operation | 23,775 | 23,186 |
| Validation | 1,039 | 1,039 |
| Bulk decode | 20,799 | 20,210 |
| Wide pairs inside bulk decode | 9,635 | 9,046 |

The [profile script](profile.sh) subtracts 500 iterations from 1,000
and divides by 500. The nested rows overlap. Across both builds, pbrs
requested four allocations totaling 4,584 bytes per read. Prost requested
seven totaling 4,064 bytes. The allocation probes run separately.

## How the result changed across builds

[Both decoders in one executable](dispatch.py) let us vary the choice
once per bulk call while keeping the surrounding code fixed. In
[32 paired blocks](linked.json) the trial won 24 on CPU time for
`readrange256`, with median ratios of 1.026× CPU and 1.026× elapsed.
The added dispatch makes this a diagnostic.

We then built separate executables. Each links Prost 0.14.4.
The table gives median **baseline time divided by trial time**, then
the faster linked Prost time divided by trial time. Each pair of numbers
shows the first and longer captures on CPUs 4 and 2. Values above 1
favor the trial. See the replay for both clocks and every case.

| Generated operation | CPU speed vs baseline | CPU speed vs faster Prost |
| --- | ---: | ---: |
| Read 256 mixed widths, controls driver | 1.029 / 1.031 | 0.983 / 0.978 |
| Same input, grouped driver | 1.029 / 1.022 | 0.854 / 0.851 |
| Read 256 IDs of five to nine bytes | 1.057 / 1.049 | 0.968 / 0.962 |
| Read 256 nine-byte IDs | 0.994 / 0.995 | 0.777 / 0.778 |
| Parse one small ID | 0.990 / 0.981 | 0.495 / 0.497 |
| Parse 256 negative IDs | 0.905 / 0.895 | 6.882 / 6.842 |
| Read 256 negative IDs | 0.984 / 0.981 | 1.144 / 1.146 |
| Parse 16 IDs across eight runs | 0.977 / 0.990 | 0.511 / 0.528 |

Across [23 controls](controls/) and [24 split-field cases](segments/),
**7/47** trial cases reached median 3× on both clocks in both captures.
**26/47** fell below parity on at least one clock in both. Count the
[12 grouped cases](groups/) separately because some inputs overlap.
The final four rows above exceeded the 1% time limit in both captures
using unrounded ratios. The unchanged Prost control also shifted by
more than 2% for 13 split-field cases initially and 10 on repeat.

The largest regression needs care. Parsing 256 negative IDs took
202 → 226 ns and 205 → 226 ns of process CPU time. In 1,000 such
parses [Callgrind](placement.py) recorded 1,000 validation calls and
zero bulk decodes. The 308 bytes of `validate_bulk_16` were identical
but moved 48 bytes earlier in the binary. The [four follow-up cases](extra.json)
in a shared executable all stayed within the 1% slowdown limit. Code
placement could affect these results. This does not establish a cause
or clear the independent builds.

**Next experiment.** With nine-byte IDs, no pair fits. The trial raised
the instruction count from 37,881 to 38,391 per read. Check for a missing
second terminator before doing extra work for a pair. Start with
`readnine256` and `readrange256` together, repeat the separate builds
and keep the full regression screen.

## Reproduce

From the repository root, score the archived samples with Python 3.12
and run the generated Rust regression test. The optional peer check
requires protoc 35.1 and Python protobuf 7.35.1 with upb.

```sh
d=docs/evidence/packed-widths-20261213
bash "$d/replay.sh"
cargo test --locked -p pbrs --test runtime packed_uint64_pairs
python3 -B "$d/peers.py"
```

The [Rust test](../../../tests/runtime.rs) checks borrowed and shared
input. Both [official peers](peers.py) agreed on the exact bytes for
50 width pairs and 50 edits, and rejected 45 truncated second values
followed by a valid field. The [conformance report](conformance.json)
covers the unchanged production decoder at
[`87f6ffe`](https://github.com/mingley/pure-protobuf/commit/87f6ffef65328fbcfab4105a442dc22f68037675)
through edition 2023. The trial passed the library, runtime and repeated
storage tests in a scratch checkout only.

For a fresh local capture, keep `281bf08` in the clone. Use Linux,
Rust 1.100.0, protoc 35.1, GNU patch, binutils, taskset and Valgrind 3.24.
The [build script](build.sh) works in a new directory. The initial
capture pins itself to the highest available logical CPU. Set
`REPEAT_CPU` to a different allowed CPU.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash "$d/replay.sh" "$work/run"
```

The shared AMD EPYC 9V74 host used thin LTO and one codegen unit. Each
capture used 16 shuffled blocks with alternating peer and revision order.
The repeat quadrupled iterations. [Scoring](../packed-validate-20261212/score.py)
selects the faster Prost separately per block and clock. These are
warm process CPU and elapsed batch measurements. Per-operation tails,
isolated hardware, Arm, direct C and C++ comparisons and RPC performance
remain open for this experiment.
