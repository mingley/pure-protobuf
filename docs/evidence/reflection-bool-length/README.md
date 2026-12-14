# How many bytes does a repeated protobuf bool field need?

With `pbrs` and the `reflect` feature, call `serialized_len()` to find
out how many bytes a message needs before you send it. Use `Value::Bool`
for each flag, even when your input uses zeros and ones. In a packed
field, `false` and `true` both occupy **one byte**. A mismatched value
such as `Value::Int32(1)` contributes no bytes.

For `repeated bool flags = 5;` in [this proto3 schema](../reflection-packed-20261213/cases.proto),
the packed field has a one-byte tag. The prefix grows by one byte
when the 128th flag arrives.

| Number of flags | Tag | Payload length in hex | Total bytes |
| ---: | --- | --- | ---: |
| 0 | omitted | omitted | 0 |
| 1 | `2a` | `01` | 3 |
| 127 | `2a` | `7f` | 129 |
| 128 | `2a` | `80 01` | 131 |
| 256 | `2a` | `80 02` | 259 |

## Check a size limit before writing

Load your descriptor pool once. Pass the `study.Samples` descriptor
to this function. The result is `None` if the encoded message would
exceed the caller's byte limit. The output includes the field tag and
length prefix. Transport framing is separate.

```rust
use pbrs::{DynamicMessage, MessageDescriptor, Serialize, SerializeError, Value};
use std::sync::Arc;

fn encode_flags(
    descriptor: Arc<MessageDescriptor>,
    flags: &[bool],
    limit: usize,
) -> Result<Option<Vec<u8>>, SerializeError> {
    let mut message = DynamicMessage::new(descriptor);
    for &flag in flags {
        message.push(5, Value::Bool(flag));
    }
    if message.serialized_len() > limit {
        return Ok(None);
    }
    message.serialize().map(Some)
}
```

If you don't have a size limit, [serialize directly](../reflection-fixed-fresh/README.md)
to avoid a separate pass over the message. To reuse a fixed buffer,
[write to a slice](../reflection-fixed-length/README.md).

[Run the example](example.sh) at the repository root with Bash,
Python 3, Rust, `protoc` 35.1 and the [locked dependencies](../reflection-person-20261207/consumer.lock)
cached. The example checks exact fits, one byte too little and
the output bytes produced by `protoc`.

```bash
(
    set -euo pipefail
    study="$PWD/docs/evidence/reflection-bool-length"
    out="$(mktemp -d)/example"
    bash "$study/../reflection-child/prepare.sh" "$out"
    git archive d3b88356b9711313203635b272580cb068919e94 Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C "$out/probe/pbrs-0.2.4"
    cd "$out"
    bash "$study/example.sh"
)
```

## What did the experiment change?

**PK-18s · local dev-loop · December 14, 2026.** The starting point was
[`319e561`](https://github.com/mingley/pure-protobuf/commit/319e561e325bad0710ee900233b2bfcbfa4898de).
We compared five ways to size the [256 alternating booleans](../reflection-packed-20261213/cases.py)
in `study.Samples.flags`. All used the existing writers and message
representation. The [main comparison](samples.json.gz) below is
for the `short` trial.

The trial counts matching variants individually for lists shorter
than eight. For longer lists, it reuses the fixed-width helper.
A group of eight valid booleans adds eight bytes. When a group
contains a mismatched value, the helper checks each element from
the start of that group through the end of the list. This keeps
later flags in the count. No values need to be copied.

| Operation on 256 flags | Original instructions | Trial instructions | `prost-reflect` instructions | Requests and bytes per call |
| --- | ---: | ---: | ---: | --- |
| Size | [1,800](current-bool.svg) | [841](checked-bool.svg) | 1,680 | None |
| Write a fresh vector | 5,405 | 5,405 | 11,275 | One request for 259 bytes |
| Reuse a vector | 5,254 | 5,254 | 11,130 | None |

The size query used **53.28% fewer instructions**. The grouping
helper accounted for 654 of the 841 instructions. The [original](current.csv)
and [trial](checked.csv) writers emitted the same slices. Slice counts
exclude individual byte writes.

In each order 29 of 156 operations used fewer instructions and 13
used more. The biggest increase was 0.362% for `child-empty/reuse`.
All 20 [extra flag lengths](checked-flags.json) used fewer instructions
for sizing. No instruction counts increased in the extra short or
suffix cases. Allocation counts and bytes held across all inputs.

The [two release builds](frames.json) gained eight bytes of executable
text each. `compute_size` shrank from 4,980 to 4,912 bytes. Its
maximum unwind offset stayed at 128 bytes and the new helper's
offset was 24 bytes. These describe individual frames.

## Why keep the existing runtime?

**We rejected all five changes.** The `short` trial brought the size
query from about 99 ns to 51–53 ns, still below the 3× target. The
[original writer](../../../src/dynamic.rs) remains in place. Every row
below lost CPU time in all three blocks against both invocations of
the baseline in the named configuration. Other builds and input
orders did not always show the same direction.

| Operation | Consumer and release debug info | Original ns | Trial ns | Original / trial | Repeat / trial |
| --- | --- | ---: | ---: | ---: | ---: |
| Write 256 flags to a fresh vector | Original, 0 | 305.14 | 305.84 | 0.993 | 0.998 |
| Size an empty message | Original, 1 | 4.06 | 4.63 | 0.879 | 0.916 |
| Size an empty message | Reordered, 1 | 4.23 | 5.08 | 0.832 | 0.837 |
| Size nine doubles | Minimal, 0 | 12.19 | 12.48 | 0.971 | 0.956 |
| Size nine `fixed32` values | Minimal, 1 | 12.11 | 12.65 | 0.961 | 0.952 |

The empty query still took 39 instructions. The fresh write's
difference was under 1%. These observations justify keeping the
existing code under this card's rules. They don't identify why the
timings moved. [The report](review.py) lists all losses by configuration.

## Does it reach 3×?

For the 256-flag size query, `prost-reflect` took 1.14–1.16× as much
CPU time as the unmodified runtime in the original order. The p50 ratio was
1.00–1.01×. The table shows median CPU nanoseconds per operation
and paired ratios in the same order.
Ranges span two release builds. A ratio above one favors the trial.

| Operation | Before ns | Trial ns | Peer ns | Before / trial CPU | Peer / trial CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `bool/length` | 98.52–98.75 | 51.17–52.62 | 112.96–115.60 | 1.873–1.928 | 2.160–2.213 | 2.159–2.213 | 1.714–1.729 | 2.113 |
| `bool/fresh` | 303.85–305.14 | 303.06–305.84 | 812.41–815.80 | 0.993–0.999 | 2.651–2.678 | 2.657–2.678 | 2.506–2.534 | 2.573–2.601 |
| `bool/reuse` | 288.81–289.04 | 288.13–288.95 | 796.79–814.09 | 1.001–1.003 | 2.755–2.789 | 2.755–2.789 | 2.637 | 2.662–2.829 |
| `empty/length` | 3.79–4.06 | 3.79–4.63 | 4.97–5.53 | 0.879–1.000 | 1.071–1.428 | 1.072–1.428 | 1.500 | 1.000 |
| `one/reuse` | 22.08–22.45 | 22.43–23.00 | 140.84–142.76 | 1.002–1.011 | 6.168–6.333 | 6.167–6.331 | 5.000 | 4.634 |
| `words-9/length` | 12.22–12.48 | 12.22–12.55 | 67.82–69.89 | 0.979–1.022 | 5.542–5.765 | 5.539–5.765 | 2.667 | 3.258–3.548 |
| `double-9/length` | 12.31–12.89 | 12.37–12.93 | 71.18–73.65 | 0.988–1.003 | 5.510–5.940 | 5.507–5.937 | 2.700 | 3.000–3.871 |
| `words/fresh` | 211.51–212.08 | 210.12–211.71 | 421.47–432.20 | 1.003–1.018 | 1.998–2.052 | 1.997–2.051 | 1.893–1.932 | 1.996 |
| `words/reuse` | 189.89–189.91 | 187.36–188.62 | 413.51–417.26 | 1.001–1.020 | 2.217–2.228 | 2.217–2.227 | 2.105 | 2.180–2.294 |
| `double/fresh` | 234.12–240.12 | 231.15–234.08 | 483.69–489.46 | 0.996–1.005 | 2.020–2.071 | 2.019–2.071 | 1.980–2.033 | 2.004–2.015 |
| `double/reuse` | 184.35–184.41 | 182.85–187.38 | 431.26–445.25 | 0.989–1.014 | 2.369–2.388 | 2.368–2.382 | 2.105–2.147 | 2.311–2.343 |

`bool`, `words` and `double` contain 256 elements each. The last four
columns compare `prost-reflect` with the trial. CPU and elapsed
come from batches. The last two columns compare per-call latency.

| Cases at 3× in every block | Original before | Original trial | Reordered before | Reordered trial |
| --- | ---: | ---: | ---: | ---: |
| fresh | 35/52 | 33/52 | 35/52 | 35/52 |
| reuse | 42/52 | 42/52 | 42/52 | 40/52 |
| length | 21/52 | 21/52 | 21/52 | 21/52 |

Across both orders together, the current runtime reached 3× for
**33/52** fresh, **42/52** reused and **21/52** size cases. For the
trial those counts were 32, 40 and 21. We require 3× on CPU, elapsed
time, p50 and p99 in every block of both builds. The counts vary
between runs. For example, the earlier `count` experiment measured
30, 42 and 20 on the same baseline. See [its raw data](trials.json.gz)
for that separate run.

## Which alternatives failed?

The [trial record](trials.json.gz) includes source patches against
`319e561e325bad0710ee900233b2bfcbfa4898de`. The smaller consumer
runs a separate preliminary check before the full timing experiment.
Ratios below compare CPU time on the baseline with the trial.
The repeat runs the exact same baseline executable.

- `group` sent eight or more booleans through the existing grouped
  size helper. It saved 53.28% of the instructions for 256 flags,
  but sizing nine `fixed32` values slowed in the smaller default
  release build (0.968 and 0.985 on the two baselines).
- `width` assigned booleans a one-byte width in the fixed-width macro.
  In the smaller release build with debug info, sizing nine `fixed32`
  values lost on CPU (0.978 and 0.969), as did sizing nine doubles
  (0.978 on both).
- `count` counted matching variants in every group, including mixed
  groups. Sizing 256 flags took 81.41–82.15 ns instead of
  99.12–100.43 ns in the original order. The smaller consumer passed.
  In the full default release build, sizing an empty message lost
  in both orders (0.875 and 0.882 against the first baseline).
  Sizing nine doubles and writing 256 doubles to a fresh vector also
  lost in the reordered default build (0.977 and 0.958).
- `all` used the grouped helper even for lists shorter than eight.
  It exceeded the 1% instruction limit on 14 primary operations, one
  suffix operation and the one-, two- and seven-flag size queries.
  The two-flag query rose from 202 to 217 instructions.

The `group` and `short` sources differ in how they handle small
lists. `group` relies on the existing varint loop for those. `short`
checks the variant directly. All 402 shared operations had identical
instruction counts, allocation requests and requested bytes. The
compiled `compute_size` functions had the same size but different
branch targets. The initial loss on nine `fixed32` values was absent
from the preliminary `short` check, then appeared in the smaller
build with debug info during the full run. The measurements don't
isolate the effect of any one branch.

## Check the evidence

Use Python 3.12 at the repository root. The first command reports
timing losses in every configuration and lists which cases miss 3×.
The CSV includes every paired comparison. The last command shows
the preliminary checks and accepts a trial name to print its patch.

```bash
study=docs/evidence/reflection-bool-length
python3 -B "$study/review.py"
csv=$(mktemp)
python3 -B "$study/review.py" --csv > "$csv"
echo "CSV saved in $csv"
python3 -B "$study/trials.py"
```

**Scope.** These local dev-loop results cover dynamic reflection.
They don't establish generated binding, direct kernel or gRPC performance.
The [consumer](../reflection-packed-20261213/probe.rs) parses the same
`protoc` inputs in both libraries and checks sizes and output bytes
before timing. The [lockfile](../reflection-person-20261207/consumer.lock)
pins `prost-reflect` 0.16.5 and Prost 0.14.4.

- The [timing driver](../reflection-fixed-write/measure.py) runs
  12 rounds in three balanced blocks. Each round runs the trial, the
  peer and two invocations of the same baseline binary. We compare
  paired medians. A consistent CPU direction requires agreement in
  all three blocks against both baseline invocations within a given
  build and input order.
- [Raw timings](samples.json.gz) include the original and reordered
  fixtures and [a smaller consumer](../reflection-one-control/minimal.rs)
  in release builds with debug info levels 0 and 1. CPU and elapsed
  time come from batches. We timed 4,096 individual calls for p50
  and p99, or 1,024 for deep inputs. Clock overhead matters for short
  operations. These checks give no confidence interval.
- We require a consistent CPU win for the 256-flag size query in both
  full builds and both orders. We reject a consistent CPU loss for
  boolean writes, sizing an empty message, writing one packed integer,
  sizing nine `fixed32` values or doubles, or writing either 256-value
  numeric field. We check fresh and reused output separately.
- [Callgrind counts](current.json) are for 256 operations (16 for
  depth cases). The CSV divides these totals per operation.
  [Allocation traces](current.trace) count requests and requested
  bytes per operation. Both come from separate runs of the debug-info
  build. The CSV joins those measurements to both full timing builds.
  We require at least 2% fewer instructions on the target and at most
  1% extra on each control, with no extra allocation cost.
- We also checked 52 additional short inputs, ten inputs with
  [suffix fields](../reflection-packed-preflight/suffix.py) and
  [20 boolean counts](flags.py) from one to 129. These additional
  fixtures cover instruction and allocation cost only.

Run [the measurement](reproduce.sh) from a full checkout with cached
consumer dependencies and several GiB of temporary space. The host
was a shared Linux x86-64 AMD EPYC 9V74 with Rust 1.100.0, GNU binutils,
Valgrind 3.24.0, `protoc` 35.1, Python 3.12 and protobuf 7.35.1.
Choose an available CPU.

```bash
CPU=2 bash docs/evidence/reflection-bool-length/reproduce.sh
```

## Compatibility checks

The [new test](../../../tests/dynamic.rs) covers absent and mismatched
values, all-true and all-false lists through 17 items, and alternating
flags with an extra integer in the second group. It checks both
sides of the 127-byte boundary with an unknown suffix. Each case
checks length, fresh output, appended output and every possible split
of the destination buffer.

At [`d3b8835`](https://github.com/mingley/pure-protobuf/commit/d3b88356b9711313203635b272580cb068919e94),
467 focused tests and the standalone descriptor consumer passed.
Both Rust 1.85.0 and 1.100.0 passed 230 `reflect`-only tests.
[Google v35.1](conformance.json) passed twice in required mode and
once in recommended mode, with 5,631 binary/JSON and 909 text cases
per run through Edition 2023. Edition 2024 remains a separate gap.
Run from the repository root. The [conformance script](../../../scripts/conformance.sh)
can build the pinned Google runner on first use.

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

**PK-18t** will measure `write_packed_values` for packed booleans.
The fresh and reused writers still used 5,405 and 5,254 instructions
for 256 flags. Check whether emitting eight matching flags as one
slice reduces CPU time. Keep the scalar fallback for partial or mixed
groups. Preserve the existing length and allocation checks, and
compare every split of the destination buffer with `protoc` output.
