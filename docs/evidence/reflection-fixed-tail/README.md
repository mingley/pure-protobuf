# Append packed fixed32 values to a Rust protobuf message by field number

Use the `reflect` feature of `pbrs` for dynamic messages.
The descriptor decides whether the wire format is packed.
A `repeated fixed32` field takes `Value::Uint32`. Its signed counterpart
`sfixed32` takes `Value::Int32`. `DynamicMessage::push` accepts either,
but packed output skips a value that doesn’t match the descriptor.
If the field number comes from a caller, check it once before appending
the batch. This example returns `false` and leaves the message alone if
the field is missing or has the wrong type or cardinality.

```rust
use pbrs::{Cardinality, DynamicMessage, FieldType, Value};

fn append_words(message: &mut DynamicMessage, number: u32, words: &[u32]) -> bool {
    let Some(field) = message.descriptor().field(number) else {
        return false;
    };
    if field.cardinality != Cardinality::Repeated || field.field_type != FieldType::Fixed32 {
        return false;
    }
    for &word in words {
        message.push(number, Value::Uint32(word));
    }
    true
}
```

[Run this example](example.sh) with the [sample schema](../reflection-packed-20261213/cases.proto)
using the commands below. On `study.Samples`, appending 0 through 8 to
field 2 produces a 38-byte message from an empty one. That includes the
tag and the payload length. If you need an exact buffer size, use
[`serialized_len()`](../reflection-fixed-length/README.md) after the edits.

To run just this example, use a full checkout, Python 3, `protoc`
35.1, Bash and Rust with the [locked dependencies](../reflection-person-20261207/consumer.lock)
cached. From the repository root, run the following. The assertions
check both a new vector and a fixed-size slice.

```bash
(
    set -euo pipefail
    study="$PWD/docs/evidence/reflection-fixed-tail"
    dest="$(mktemp -d)/example"
    bash "$study/../reflection-child/prepare.sh" "$dest"
    git archive 93d8063067f5be5748a7e41d2501429a3ff8ea22 Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C "$dest/probe/pbrs-0.2.4"
    cd "$dest"
    CARGO_NET_OFFLINE=true bash "$study/example.sh"
)
```

## Why did the single-value shortcut stay out of the runtime?

**PK-18o · December 14, 2026 · local dev-loop.** We kept the
[tests](https://github.com/mingley/pure-protobuf/commit/93d8063067f5be5748a7e41d2501429a3ff8ea22)
and rejected the optimization. It saved 16 instructions on both target
queries. A separate case used more CPU in five different orders of one
release build. The current public API and runtime are unchanged.

In [PK-18n](../reflection-fixed-length/README.md), checking the size of
nine words or doubles took more CPU time than before the grouped loop
in all six blocks. One value was left after a complete group. The
original length check set up a separate sum even for that one value.

The `complete` trial in [the archive](trials.json.gz) counts all values
in one multiplication when the grouped pass consumes the whole list.
With a single value left, it calls the existing type check once
and adds either its width or zero. Longer tails still use the scalar
sum. A failed group always takes that path so a mismatch
can never hide a later valid value.

| Size query | Wire bytes | [Before grouping](shape.json) | [Previous](current.json) | [Trial](checked.json) | Change from previous | [Peer](peer.json) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Nine fixed32 | 38 | 216 | 212 | 196 | −7.55% | 921 |
| Nine doubles | 74 | 226 | 221 | 205 | −7.24% | 924 |
| Mixed message with nine of each | 134 | 822 | 812 | 780 | −3.94% | 4,180 |
| Fifteen fixed32 | 62 | 250 | 251 | 252 | +0.40% | 943 |
| Fifteen doubles | 122 | 260 | 260 | 261 | +0.38% | 946 |

These are rounded instructions per size query. The grouped helper fell
from 55 to 39 instructions per call in both the
[previous fixed32](current-words-9.svg) and [trial fixed32](checked-words-9.svg)
profiles, and in the [previous double](current-double-9.svg) and
[trial double](checked-double-9.svg) profiles. That accounts for all
16 instructions saved on each nine-value field.

[The writer](../reflection-packed-preflight/README.md) still handles
a single packed field directly. Its instruction counts were unchanged
for fresh and reused output on both nine-value records. All
[104 write counts and slice totals](checked.csv) matched the
[previous run](current.csv). The two targets used no allocation for
length or reused output. [Fresh output](checked.trace) took one request
for 38 or 74 bytes, matching [the peer](peer.trace).

In both builds the consumer's [text size](frames.json) grew by 312
bytes. Each of the six specializations of `grouped_fixed_len` grew
from 285 to 311 bytes. The maximum stack offsets in the unwind data
were unchanged at 24 bytes for the helper and 128 for `compute_size`.
These offsets describe individual functions.

## Did sizing recover?

The numbers below are medians of paired time ratios across 12 rounds in
each of two release builds. The first time is divided by the second.
Ratios above one favor the second implementation. The peer is `prost-reflect`
0.16.5 with Prost 0.14.4.

| Size query | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Nine words, previous / trial | 1.055–1.063 | 1.054–1.063 | 1.000 | 1.000 |
| Nine doubles, previous / trial | 1.035–1.064 | 1.034–1.064 | 1.000 | 1.000 |
| Nine words, before grouping / trial | 0.948–0.984 | 0.948–0.984 | 1.000 | 1.000 |
| Nine doubles, before grouping / trial | 0.995–1.000 | 0.994–1.000 | 1.000 | 1.000 |
| Nine words, peer / previous | 5.489–5.693 | 5.488–5.691 | 2.667 | 3.258 |
| Nine doubles, peer / previous | 5.660–5.840 | 5.658–5.837 | 2.667–2.700 | 3.871 |
| Nine words, peer / trial | 5.862–6.091 | 5.861–6.087 | 2.667 | 3.258 |
| Nine doubles, peer / trial | 5.999–6.095 | 5.997–6.091 | 2.667–2.700 | 3.871 |

In all six original blocks both target queries used less CPU with
the trial than with the previous runtime. Median CPU per operation fell from 12.50–12.51
to 11.75–11.76 ns for words and from 12.33–12.97 to 11.99–12.10 ns for
doubles. The implementation before grouping still led on nine words.
The p50 for each target stayed at 30 ns including clock overhead,
**below the 3× goal** relative to the peer's 80–81 ns. On the mixed
record p50 fell from 60 to 50 ns. Its p99 stayed at 61 ns.

Across five [fixture orders](orders.json) and two builds, the trial
beat the previous runtime on both nine-value queries in all ten paired
CPU medians. Against the code before grouping, the trial won only one
of ten on nine words and six on nine doubles. The gains only partly
recovered the earlier loss.

## Where do we still lose?

For a case to pass here, each of CPU, elapsed, p50 and p99 must reach
3× against the peer in every four-round block of the original order.
**Previous** shows the runtime still on `main` at the time of this test.
**Trial** shows the rejected shortcut.
The [gap audit](../../gap-audit.md) tracks generated Rust, the Google
kernel and both gRPC endpoints separately.

| Dynamic operations reaching 3× | Before grouping | Previous | Trial |
| --- | ---: | ---: | ---: |
| Fresh output | 30/52 | 32/52 | 35/52 |
| Reused vector | 41/52 | 42/52 | 42/52 |
| Size query | 19/52 | 19/52 | 21/52 |

- Five cases crossed 3× in this run. They included fresh output for seven,
  fifteen and seventeen doubles and size queries for `depth-64` and
  `scalar`. They used the same instruction counts as before. A
  [previous measurement](../reflection-fixed-length/README.md) of the baseline
  already reached 34/52 fresh and 21/52 size cases. Counts vary by run.
- CPU was higher in all six blocks on `words-8/reuse`, `several-1/fresh`,
  `control-1-1/fresh` and `control-1-2/fresh`. The peer led slightly
  on empty fresh output in one build. The [report](study.sh) lists
  every ratio below 0.95 against the previous runtime.
- For 256 values the trial used less CPU in seven of ten comparisons
  on words and all ten on doubles. **One packed integer lost in all
  five orders with debug info**, including with that record first.
  The default release build won four of five. See the breakdown below.
- The largest instruction increase was 0.40% on fifteen words. The
  [52 additional short records](checked-wide.json) stayed flat and
  [ten suffix cases](checked-suffix.json) were flat or better.
  The [second fixture order](checked-late.json) also peaked at +0.40%. Allocation counts and requested bytes were unchanged.

### Why guard one integer?

The [single-field writer](../reflection-packed-preflight/README.md)
has its own validation path. Reusing a vector to write a single
`int32` never calls the fixed-width helper. Instruction and allocation
counts stayed the same. The table shows median paired CPU ratios
(previous / trial). Values below one favor the unchanged runtime.

| Input order | Default release | Release with debug info level 1 |
| --- | ---: | ---: |
| Original | 1.026 | 0.974 |
| Two records exchanged | 0.965 | 0.949 |
| Nine doubles first | 1.026 | 0.976 |
| Nine words first | 1.007 | 0.928 |
| One integer first | 1.018 | 0.938 |

The sign changed with the build. The five losses in the right column
triggered the card's rejection rule. Code layout is one possibility.
The data cannot identify the cause.

## Inspect the results without recompiling

Use Python 3.12, GNU sed and Bash from the repository root. The
[checker](check.py) prints target ratios, control increases, every
miss and each extra order. The [CSV](study.sh) gives absolute times
and ratios against the trial for all 156 operations.

```bash
study=docs/evidence/reflection-fixed-tail
python3 -B "$study/check.py"
python3 -B "$study/trials.py"
python3 -B "$study/controls.py"
python3 -B "$study/controls.py" partial
python3 -B "$study/controls.py" separate
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/packed-tail.csv
```

| Label in files | Source |
| --- | --- |
| `shape` | [Before grouping, 38ca3af](https://github.com/mingley/pure-protobuf/commit/38ca3afcbcc4a9fc907cb1d6cd6a2af5870bc30d) |
| `current` | [Previous runtime, 4d8bc57](https://github.com/mingley/pure-protobuf/commit/4d8bc571d300c53b23dcc8f1ed650536e000b0d9) |
| `checked` | Rejected `complete` patch against `current`. Print with `python3 -B docs/evidence/reflection-fixed-tail/trials.py complete`. |
| `peer` | `prost-reflect` in the `current` executable |

The three baseline datasets matched the [previous study](../reflection-fixed-length/README.md)
on all 342 primary and additional operations for encoded length,
instruction count, allocation count and requested bytes. All timing
runs used freshly built executables on the same host.

## What else did we try?

[Eleven variants](trials.json.gz) reduced instructions on nine
values. Three exceeded the 1% limit on another operation. For
example, moving the sum into its own function (`residual`) raised
instructions for fifteen words by 5.18%. To view any patch against
`4d8bc57`, run `python3 -B docs/evidence/reflection-fixed-tail/trials.py residual`.

Checking all remaining values together (`partial`) looked better
at first. It removed 23 instructions on each target and saved 15–16%
on fifteen values. In an [independent repeat](controls-partial.json.gz),
256 doubles took more CPU in the default release build in both orders
(previous / trial 0.966 and 0.953). The single packed integer used more
CPU in all four comparisons. We rejected that change.

A [separate fallback](controls-separate.json.gz) protected the long
inputs, but the nine-double CPU ratio fell to 0.961 in one comparison.
The shorter `complete` patch checked the single trailing value directly.
All four [two-way comparisons](controls.json.gz) favored it for both
targets and both long lists. Reusing a buffer for one integer was close,
with ratios of 1.009 and 1.023 in the default release build and 0.996
and 0.993 with debug information.

`trials.py` reports the first eight balanced rounds of each screen.
Sets 1–3 used debug info level 1. Sets 4 and 6 used the default release
profile and sets 5 and 7 added debug info. The file keeps nine size
and write cases from each run, plus all 156 cost records per patch.
The separate two-way test ran eight paired rounds per build and order.
It exchanged the two long inputs, then restored their names for reporting.

## Reproduce the measurement

Use a full git checkout with the [consumer's locked dependencies](../reflection-person-20261207/consumer.lock)
cached. These runs used Linux x86-64 on an AMD EPYC 9V74, CPU 2, Rust
1.100.0, GNU binutils, Valgrind 3.24.0, `protoc` 35.1, Python 3.12
and protobuf 7.35.1. Choose an available core with `CPU` and run
from the repository root in Bash. Allow several GiB for build products
and Callgrind files.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fixed-tail"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
before=4d8bc571d300c53b23dcc8f1ed650536e000b0d9
pre=38ca3afcbcc4a9fc907cb1d6cd6a2af5870bc30d
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
python3 -B "$study/trials.py" complete > "$out/complete.patch"
bash "$study/study.sh" --prepare
for side in current shape checked; do
    revision=("$before")
    if [[ $side == shape ]]; then revision=("$pre"); fi
    if [[ $side == checked ]]; then revision+=("$out/complete.patch"); fi
    for script in "$base/build.sh" "$prior/trace.sh" "$fresh/emissions.sh" "$prev/release.sh"; do
        bash "$script" "$side" "${revision[@]}"
    done
    if [[ $side == current ]]; then
        for backend in upb python; do
            PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$base/check_inputs.py"
        done
    fi
    bash "$base/check_consumer.sh"
    bash "$study/../reflection-packed-child/packed.sh"
    bash "$fresh/wrappers.sh"
    bash "$prev/example.sh"
    bash "$study/../reflection-fixed-length/example.sh"
    if [[ $side == checked ]]; then bash "$study/example.sh"; fi
done
python3 -B profile.py peer
bash "$study/flames.sh" current shape checked
python3 -B frames.py
python3 -B spread.py current checked shape peer
python3 -B "$study/../reflection-packed-preflight/suffix.py"
for debug in 1 0; do taskset -c "${CPU:-2}" python3 -B timing.py "$debug"; done
taskset -c "${CPU:-2}" python3 -B orders.py
taskset -c "${CPU:-2}" python3 -B "$study/controls.py" --measure
python3 -B "$study/check.py" "$out"
python3 -B report.py "$out"
```

### How to read the data

- The [consumer](../reflection-packed-20261213/probe.rs) parses the
  [same inputs](../reflection-short/inputs.py) into each library's
  dynamic type and checks lengths and encoded bytes outside timing.
  The trials match fresh output with fresh output, reuse with reuse,
  and `serialized_len` with `encoded_len`.
- Each [release](samples-1.json.gz) [build](samples-0.json.gz) runs
  [12 balanced rounds](../reflection-preflight/timing.py). Each row
  has size, iterations, batch CPU and elapsed time, then per-call
  p50 and p99 in nanoseconds from 4,096 individual calls. Clock
  overhead matters for tiny operations.
  The [additional orders](orders.json) swap `child-words` with
  `control-2-2` or move one target or the single integer into the
  first slot. Each has one four-round block per build. Operations in
  a slot still run fresh, reused, then length.
- [Callgrind](../reflection-short/profile.py) uses separate
  debug-info 1 runs. Each row holds size, total instructions, allocation
  requests per operation and requested bytes per operation. Divide
  instructions by 256 or by 16 for depth slots. The same slots are
  used for the [short records](../reflection-siblings/spread.py).
  The [allocation counter](../reflection-person-20261207/pool-reuse/meter.rs)
  checks that all storage is freed. The slice totals exclude individual
  byte writes and allocator copies.
- Reject a trial if a control gains more than 1% in instructions,
  if either target saves less than 2%, or if allocation cost increases.
  Reject repeatable CPU losses on long lists and the single packed
  integer across fixture orders. Keep wire correctness as the first gate.

## Compatibility checks

The [tests](../../../tests/dynamic.rs) cover all six fixed-width types.
They exercise every possible mismatch position and fully matching lists
of eight through fifteen values. The nested case starts with eight
doubles and 53 bytes of unknown data. A ninth double grows the child from
120 to 128 bytes. An unsigned integer in its place must be skipped. Both
cases check the outer length prefix and every split in a chained sink.
The wider suite includes maps, groups, MessageSet and oversized output.

The test commit passed 464 focused tests and the standalone descriptor
consumer. Rust 1.85.0 and 1.100.0 each passed 227 tests with only the
`reflect` feature. [Google v35.1](conformance.json) passed twice in
required mode and once in recommended mode. Each pass had 5,631
binary/JSON and 909 text successes through Edition 2023. This suite
doesn't cover Edition 2024.

To repeat the local checks, run these commands at the test commit.
The [conformance script](../../../scripts/conformance.sh) can build
the pinned Google runner on first use.

```bash
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge \
    --test depth --test conformance_json_output --test differential_binary \
    --test runtime --test google_shared --test wire_out_dyn \
    --test unknown_group_depth --test json_nested_descriptors
cargo test --locked -p pbrs --test codegen_shared_descriptors standalone_literal_preserves_descriptor_bytes_and_reflection
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo +1.85.0 test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cargo deny --offline --locked --workspace check
bash scripts/conformance.sh
```

## Next experiment

PK-18p will isolate the single-integer result. Run the previous runtime
and the `complete` trial with that record alone, with the full fixture
list and in a second consumer. Compare instruction profiles, symbol
addresses and CPU time before changing the loop again. The stored
[controls](controls.json.gz) preserve the evidence that a shorter
two-way screen can miss a loss in the four-way run.

The larger write gap is still open. In this run the unchanged writer
used 3,021 instructions for 256 words and 3,026 for 256 doubles with a
reused vector. CPU ratios against the peer were 2.19–2.27× for words
and 2.30–2.40× for doubles. A previous [shared-loop experiment](../reflection-fixed-length/README.md#where-did-it-lose)
exceeded the instruction limit on 30 operations. Keep short records
in the comparison when revisiting long writes.
