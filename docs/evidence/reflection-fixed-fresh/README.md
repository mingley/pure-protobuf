# Serialize a reflected protobuf message to a new vector

Use `DynamicMessage::serialize()` when the receiver needs its own
`Vec<u8>`. If you already have a buffer, [append with
`encode`](../reflection-fixed-write/README.md) instead. Neither call
needs a separate size query for a growable vector.

## Read packed values and write one tag per value

Suppose a device sends a repeated `fixed32` field packed into one
length-delimited record. A consumer needs the same field expanded
with one tag per value. Keep the field number and element type
unchanged. Use a descriptor with `[packed = false]` to select the
output representation.

```proto
syntax = "proto3";
package example;
message Packed   { repeated fixed32 words = 16; }
message Expanded { repeated fixed32 words = 16 [packed = false]; }
```

With `pbrs` and its `reflect` feature, load the descriptor set once.
Pass the `example.Expanded` descriptor to this function to read
either input form and return expanded bytes.

```rust
use pbrs::{DynamicMessage, MessageDescriptor, Serialize};
use std::sync::Arc;

fn reencode(
    descriptor: Arc<MessageDescriptor>,
    bytes: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let message = DynamicMessage::parse_with(descriptor, bytes)?;
    Ok(message.serialize()?)
}
```

For nine values, the packed form takes 39 bytes and the expanded
form takes 54. The payload is 36 bytes either way. Field 16 has a
two-byte tag, which appears once with a one-byte length in packed
output, or nine times in expanded output.

[Run this example](example.sh) from the repository root with Bash,
Rust, Python 3, `protoc` 35.1 and the [locked consumer
dependencies](../reflection-person-20261207/consumer.lock) cached.
It checks all four input and output combinations against `protoc`.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fixed-fresh"
out="$(mktemp -d)/example"
bash "$study/../reflection-child/prepare.sh" "$out"
git archive 7b08d9af416d6a309379e931614d6390728a9980 Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C "$out/probe/pbrs-0.2.4"
(cd "$out" && bash "$study/example.sh")
```

## Why keep the existing runtime?

This **dev-loop** study on December 14, 2026 tested seven ways to
count packed fixed-width values in the fresh writer. **We rejected all seven.** The best
candidate (`sized`) saved 631 instructions per long write but slowed
a size query for nine doubles in a small program. This study covers
dynamic reflection. Generated messages, kernel calls and gRPC need
their own comparisons.

The [current writer](../../../src/dynamic.rs) checks each value before
reserving room for a packed field. It has to skip values that don't
match the descriptor. The trial borrowed the size query's group check
for six fixed-width types. It counted a group of eight only when
every element matched. It fell back to individual checks starting
at the first mixed group. Only the top-level fresh writer opted in.
Caller-owned sinks and child writes kept the scalar path.

| 256 values | Current instructions | Trial instructions | Peer instructions | Bytes requested by each |
| --- | ---: | ---: | ---: | ---: |
| `fixed32` | [3,172](current-words.svg) | [2,541](checked-words.svg) | 7,393 | 1,027 |
| `double` | [3,550](current-double.svg) | [2,919](checked-double.svg) | 7,770 | 2,051 |

The [current writer](current.trace), [trial](checked.trace) and
[peer](peer.trace) each requested one allocation per target output.
The [trial](checked.csv) and [current writer](current.csv) each emitted
33 slices plus one individual byte per target. The [release builds](frames.json)
grew by 128 bytes of executable text. The `serialize` symbol grew from
9,094 to 9,206 bytes. Its maximum unwind offset held at 528 bytes.
That offset describes one frame only.

In both input orders, 25 of the 156 operations used fewer instructions
and two used more. The largest increase was 0.147% on `words-15/fresh`.
The largest increase among 52 additional short records was 0.099% on
`nested-2/reuse`. No suffix case rose. Allocation counts and requested
bytes held throughout.

## Does it reach 3×?

**Both long writes still miss 3×.** With the unchanged runtime,
`prost-reflect` took 2.01–2.08× as much CPU time for `fixed32` and
2.02–2.09× for doubles. The table shows median CPU nanoseconds per
operation and paired ratios in the original order.
Ranges span two release builds. A ratio above one favors the trial.

| Operation | Before ns | Trial ns | Peer ns | Before / trial CPU | Peer / trial CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `words/fresh` | 211.56–211.98 | 168.49–169.17 | 424.05–437.74 | 1.242–1.258 | 2.511–2.575 | 2.509–2.565 | 2.394–2.436 | 2.405–2.448 |
| `double/fresh` | 233.43–234.48 | 188.53–189.45 | 472.47–483.26 | 1.202–1.229 | 2.483–2.580 | 2.482–2.578 | 2.300–2.336 | 2.249–2.271 |
| `child-words/fresh` | 263.43–264.39 | 261.93–273.80 | 628.41–645.06 | 0.973–1.002 | 2.356–2.383 | 2.358–2.383 | 2.287–2.307 | 2.355–2.375 |
| `one/reuse` | 22.42–22.79 | 22.25–22.40 | 146.78–152.92 | 1.006–1.014 | 6.735–6.917 | 6.741–6.915 | 5.000 | 4.415–4.756 |
| `words/reuse` | 190.51–190.53 | 189.20–191.98 | 415.47–427.56 | 1.001–1.002 | 2.175–2.272 | 2.175–2.272 | 2.105–2.155 | 2.232 |
| `double/reuse` | 184.59–192.22 | 188.51–189.40 | 438.63–446.22 | 0.987–0.988 | 2.332–2.343 | 2.332–2.342 | 2.105–2.205 | 2.209–2.368 |
| `words/length` | 49.83–53.05 | 49.83–49.98 | 110.84–117.36 | 0.999–1.064 | 2.215–2.310 | 2.212–2.309 | 1.714–1.729 | 2.113–2.183 |
| `double/length` | 50.25–53.27 | 50.41–50.57 | 113.43–117.17 | 0.999–1.055 | 2.247–2.317 | 2.242–2.311 | 1.857 | 2.268–2.331 |
| `words-9/length` | 12.43–12.49 | 11.92–12.23 | 70.81–71.66 | 1.021–1.023 | 5.827–5.944 | 5.825–5.941 | 2.667 | 3.258 |
| `double-9/length` | 12.39–13.00 | 12.19–12.32 | 72.87–75.28 | 0.990–1.052 | 5.885–6.097 | 5.882–6.094 | 2.667 | 3.000–3.871 |

`words` and `double` contain 256 elements each. The last four
columns compare `prost-reflect` with the trial. CPU and elapsed
come from batches. The last two columns compare per-call latency.

| Cases at 3× in every block | Original before | Original trial | Reordered before | Reordered trial |
| --- | ---: | ---: | ---: | ---: |
| fresh | 32/52 | 34/52 | 33/52 | 34/52 |
| reuse | 42/52 | 42/52 | 42/52 | 42/52 |
| length | 19/52 | 19/52 | 19/52 | 21/52 |

Across **both** orders together the current runtime qualified on
**30/52** fresh, **42/52** reused and **18/52** size cases. The trial
reached 31, 42 and 19 respectively. A case must meet 3× on CPU,
elapsed time, p50 and p99 in every four-round block and both builds.
The [report](results.py) lists each miss.

## Where did the trial lose?

The smaller [consumer](../reflection-one-control/minimal.rs) with
release debug info level 1 took 12.35 ns to size nine doubles on
the original binary and 12.86 ns on the trial. In three four-round
blocks the CPU ratios were 0.970, 0.959 and 0.958. A second invocation
of the same baseline gave 0.970, 0.945 and 0.960. The per-call
p50 and p99 ratios were both 1.000. This loss varied by build and
consumer. The same size query was faster in both full runs with
debug info.

The minimal build with debug info also slowed on sizing 256 doubles
(50.21 to 57.13 ns). In both full builds, `short/length` and
`words-1/length` lost in the original order. Only `empty/length` lost
in both full builds **and** both orders. Its instruction count held
at 39. These timings don't establish a cause for the losses.

| Trial | Reason to stop |
| --- | --- |
| `outline` | 46 primary operations exceeded the 1% instruction limit. The worst was `one/fresh` at +5.630%. |
| `callback`, `size` | Each exceeded it on 19 primary, 44 additional short and two suffix operations. |
| `choose` | 20 primary, 42 short and two suffix operations exceeded the limit. |
| `flag` | The minimal default build lost on sizing nine doubles. The two CPU ratios were 0.921 and 0.935. |
| `sized` | The preliminary minimal check was mixed on nine doubles. The full run above found a loss. |
| `child` | Grouping a single-field child too saved 631 instructions on `child-words/fresh`. The minimal check lost on sizing nine doubles in the default build and nine `fixed32` values with debug info. |

The [seven patches and preliminary checks](trials.json.gz) are separate
from the [full timings for `sized`](samples.json.gz). We stopped early
on the other six. The table of timings above uses `sized` throughout,
including the `child-words` row.

## How to check a result

Run these commands at the repository root with Python 3.12.
The CSV has one row per configuration, operation and process.
Append any trial name to `trials.py` to print its patch against
`28015e7d3c9580136319085ba141e70112f6a650`.

```bash
study=docs/evidence/reflection-fixed-fresh
python3 -B "$study/results.py"
csv=$(mktemp)
python3 -B "$study/results.py" --csv > "$csv"
echo "CSV saved in $csv"
python3 -B "$study/trials.py"
python3 -B "$study/trials.py" sized
```

We used the [PK-18q method](../reflection-fixed-write/README.md#how-to-check-a-result)
and [locked consumer](../reflection-person-20261207/consumer.lock).
Both libraries parsed identical `protoc` inputs before measurement.
We checked lengths and bytes outside timing. Each fresh operation
returned an owned vector. The peer was `prost-reflect` 0.16.5 with
Prost 0.14.4. [CPU and elapsed measurements](../reflection-fixed-write/measure.py)
use batches. Latency uses 4,096 individually timed calls per round
(1,024 for depth cases). Clock overhead matters for small inputs.

Each configuration has 12 rounds with balanced process order, two
invocations of the baseline, one trial and one peer. We used default
release and release with debug info level 1, swapped five pairs of
fixtures for a second input order, and ran five controls in a smaller
consumer. Ratios are medians of paired ratios. We call a direction
consistent only if all three blocks in one configuration agree against
both invocations of the baseline. This gives no confidence interval.

We required at least 2% fewer instructions on both targets, at most 1%
extra on controls and no increase in allocations or requested bytes.
A consistent CPU loss on a target, the single-integer write, either
nine-value size query or either 256-value reused write rules out a
change. [Callgrind](current.json) and [allocation tracing](peer.trace)
ran separately from timing. The CSV shows instructions per operation,
dividing batch counts by 256 (16 for depth cases), and joins those
debug-info measurements to both full timing builds.

To repeat the measurements, use [reproduce.sh](reproduce.sh) with a
full checkout and the locked dependencies cached. The shared Linux
x86-64 host ran on an AMD EPYC 9V74 with Rust 1.100.0, GNU binutils,
Valgrind 3.24.0, `protoc` 35.1, Python 3.12 and protobuf 7.35.1.
Choose an available core and allow several GiB for temporary files.

```bash
CPU=2 bash docs/evidence/reflection-fixed-fresh/reproduce.sh
```

## Compatibility checks

The [test](../../../tests/dynamic.rs) reads nine packed values using
the expanded descriptor. It checks the size, fresh bytes, appending to
a nonempty buffer and every split in a chained output sink. Existing
tests cover mixed values, map and group fields, unknown data, nested
messages, size boundaries and oversized output.

On [`7b08d9a`](https://github.com/mingley/pure-protobuf/commit/7b08d9af416d6a309379e931614d6390728a9980)
466 focused tests and the standalone descriptor consumer passed.
The `reflect`-only builds passed 229 tests each on Rust 1.85.0 and
1.100.0. The library source matches `28015e7`.

[Google v35.1](conformance.json) passed twice in required mode and
once in recommended mode. Each run passed 5,631 binary/JSON and
909 text cases through Edition 2023. Edition 2024 remains open.
The [conformance script](../../../scripts/conformance.sh) can build
its pinned Google runner on first use.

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

**PK-18s** targets `DynamicMessage::serialized_len` on [256 alternating
booleans](../reflection-packed-20261213/cases.py). The existing runtime
executed 1,800 instructions against the peer's 1,680. Original-order
CPU was 98.74–99.17 ns against 112.92–117.59 ns, a paired advantage of
just 1.13–1.19×. The p50 ratio was 1.004×.

Every matching `Value::Bool` takes one byte, including `false`.
Counting the entire slice would include mismatched values. Profile
counting matching variants in groups for the size query alone.
Keep the writers unchanged. Check empty and mixed groups, all-false
values, lengths 127 and 128, and preserve the short controls above.
