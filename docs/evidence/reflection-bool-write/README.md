# Write packed booleans to a reusable buffer

When you send a series of snapshots, clear the output vector before
each `encode` call. This keeps its capacity. Without `clear`, `encode`
appends the next message, which can silently concatenate repeated
fields when a reader parses the bytes together.

This example uses `pbrs` with the `reflect` feature and the
[`study.Samples` descriptor](../reflection-packed-20261213/cases.proto).
Field 5 is `repeated bool flags`. Supply `Value::Bool` for each item.
For a new output vector, use `message.serialize()?`.

```rust
use pbrs::{DynamicMessage, MessageDescriptor, Serialize, SerializeError, Value};
use std::sync::Arc;

fn write_flags(
    descriptor: Arc<MessageDescriptor>,
    flags: &[bool],
    out: &mut Vec<u8>,
) -> Result<(), SerializeError> {
    let mut message = DynamicMessage::new(descriptor);
    for &flag in flags {
        message.push(5, Value::Bool(flag));
    }
    out.clear();
    message.encode(out)
}
```

For `[true, false, true]` the bytes are `2a 03 01 00 01`. The tag
`2a` and length `03` precede three one-byte values. An empty list
omits the field. [Check a size limit](../reflection-bool-length/README.md)
before writing to a bounded destination.

## Run the example

At the repo root, use Bash, Python 3, Rust, `protoc` 35.1 and the
[cached dependencies](../reflection-person-20261207/consumer.lock).
[The example](example.sh) compares 36 cases with `protoc`, covering
empty, all-false, all-true and alternating inputs through 256 flags.
It then appends an unknown field and checks every output split.
For 17 flags it also tries a non-boolean before each flag in turn.

```bash
(
    set -euo pipefail
    study="$PWD/docs/evidence/reflection-bool-write"
    out="$(mktemp -d)/example"
    bash "$study/../reflection-child/prepare.sh" "$out"
    git archive 9cf0895b90d379f4fcfdfdf5c0e6fb6cb53792b7 Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C "$out/probe/pbrs-0.2.4"
    cd "$out"
    bash "$study/example.sh"
)
```

## Why keep the existing writer?

**PK-18t · local dev-loop · December 14, 2026.** In the `chunk` trial,
both 256-flag writes cleared 3× against `prost-reflect` for CPU,
elapsed time, p50 and p99 in all three blocks of both builds and
both orders. The smallest paired block ratios were **3.28× fresh**
and **3.42× reused**. The first baseline
invocation cleared 3× in two of 48 comparisons per output mode.
Repeating the same executable gave two fresh and three reused
comparisons at 3×. The trial gains are unavailable on `main`.

We rejected the patch because three protected operations were
consistently slower with the inputs reordered. Each ratio below
divides the original CPU time by the trial CPU time. Both baseline
columns use the same executable in separate processes.

| Operation | Release debug info | First / trial | Repeat / trial |
| --- | ---: | ---: | ---: |
| Size an empty message | 0 | 0.937 | 0.936 |
| Reuse a vector for 256 doubles | 0 | 0.978 | 0.981 |
| Reuse a vector for one int32 | 1 | 0.981 | 0.973 |

These controls used the same instruction counts and allocation costs
in both implementations. None showed a consistent CPU loss in the
original order. The data cannot isolate a cause. The cgroup throttle
counter remained unchanged over the timing run.

## Does it reach 3×?

This table shows median CPU nanoseconds per operation and paired
ratios in the original order. Ranges span two release builds. A
ratio above one favors the trial. `Before` uses the first baseline
invocation.

| Operation | Before ns | Trial ns | Peer ns | Before / trial CPU | Peer / trial CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `bool/fresh` | 306.86–310.51 | 215.55–218.02 | 807.31–835.36 | 1.398–1.424 | 3.734–3.811 | 3.732–3.811 | 3.483–3.528 | 3.554–3.739 |
| `bool/reuse` | 288.65–293.44 | 205.36–206.54 | 811.46–824.88 | 1.405–1.406 | 3.941–3.957 | 3.940–3.957 | 3.595–3.635 | 3.787–3.833 |
| `bool/length` | 100.12–100.77 | 98.77–99.34 | 112.69–129.70 | 1.005–1.011 | 1.143–1.266 | 1.143–1.266 | 1.008–1.083 | 1.198–1.253 |
| `empty/length` | 3.79–4.06 | 3.95–4.34 | 4.88–5.53 | 0.964–0.987 | 1.127–1.426 | 1.125–1.426 | 1.500 | 1.000 |
| `one/reuse` | 22.77–22.91 | 22.58–23.14 | 142.59–160.18 | 0.990–1.019 | 6.283–6.854 | 6.282–6.853 | 5.000–5.517 | 4.890–5.012 |
| `words-9/length` | 12.49–12.50 | 12.47–12.50 | 68.82–78.88 | 0.989–1.000 | 5.541–6.342 | 5.538–6.340 | 2.667–3.000 | 3.258–3.887 |
| `double-9/length` | 12.61–12.98 | 12.27–12.88 | 70.83–78.22 | 1.000–1.005 | 5.548–6.364 | 5.547–6.360 | 2.850–3.000 | 3.871–4.048 |
| `words/fresh` | 212.75–218.93 | 213.71–215.15 | 428.01–445.84 | 0.995–1.008 | 2.023–2.050 | 2.023–2.050 | 1.910–1.961 | 1.954–2.015 |
| `words/reuse` | 188.34–191.76 | 191.33 | 414.50–437.81 | 0.983–1.016 | 2.168–2.251 | 2.167–2.251 | 2.105–2.203 | 2.232–2.256 |
| `double/fresh` | 234.48–253.08 | 235.39–235.73 | 468.20–471.79 | 0.988–1.071 | 2.008–2.023 | 2.008–2.023 | 1.909–1.954 | 1.959–1.996 |
| `double/reuse` | 185.41–188.51 | 185.16–189.21 | 433.86–441.26 | 0.987–1.013 | 2.235–2.393 | 2.234–2.391 | 2.105–2.200 | 2.311–2.464 |

`bool`, `words` and `double` contain 256 elements each. The last four
columns compare `prost-reflect` with the trial. CPU and elapsed
come from batches. The last two columns compare per-call latency.

| Cases at 3× in every block | Original before | Original trial | Reordered before | Reordered trial |
| --- | ---: | ---: | ---: | ---: |
| fresh | 32/52 | 34/52 | 32/52 | 32/52 |
| reuse | 42/52 | 43/52 | 42/52 | 42/52 |
| length | 21/52 | 21/52 | 20/52 | 21/52 |

For each input, require all four metrics in all blocks of **both
orders and builds**. Even two runs of the same executable can
qualify different sets of cases.

| Qualifying inputs out of 52 | First baseline | Repeat | Both baselines | Trial |
| --- | ---: | ---: | ---: | ---: |
| Fresh | 28 | 28 | 25 | 30 |
| Reuse | 42 | 42 | 42 | 42 |
| Size | 20 | 19 | 18 | 21 |

The [previous study](../reflection-bool-length/README.md#does-it-reach-3)
had a different baseline count on the same runtime.

## What changes when we write eight flags at once?

We tested
`DynamicMessage::serialize` (fresh) and `DynamicMessage::encode`
(reuse) on [256 alternating flags](../reflection-packed-20261213/cases.py)
in `study.Samples`. The [original writer](https://github.com/mingley/pure-protobuf/commit/00ebee46724efb9e3dc01c644c25468ba55d6a82)
emits one payload byte per flag. We expected fewer calls into the
output buffer to reduce CPU time.

The `chunk` trial checks eight `Value` variants and builds an
eight-byte array on the stack. It emits a slice only after all
eight match. A short or mixed group and everything after it go
through the original scalar loop. That loop skips wrong variants
but keeps valid flags on both sides of them. Sizing is unchanged.

| Operation | Original instructions | Trial instructions | `prost-reflect` instructions | Allocations on all three |
| --- | ---: | ---: | ---: | --- |
| Fresh | [5,405](current-fresh.svg) | [3,734](checked-fresh.svg) | 11,275 | One 259-byte request |
| Reuse | [5,254](current-reuse.svg) | [3,583](checked-reuse.svg) | 11,130 | None |
| Size | 1,800 | 1,800 | 1,680 | None |

The payload writer fell from 3,344 to 1,673 instructions per
operation. The trial saved **30.92%** of fresh and **31.80%** of
reused instructions. [Before](current.csv), the slice counter saw
only the two-byte length prefix. [After](checked.csv), it counted
the prefix and 32 slices of eight flags. The counter excludes
individual byte writes, including the tag.

[Executable text](frames.json) grew by 1,356 bytes in both full
builds. The two copies of the boolean writer each grew from 129
to 139 bytes with a 48-byte maximum unwind offset. The helper used
378 bytes of code with a 96-byte offset. These describe individual
frames. `serialize`, `compute_size` and the fixed-width helpers
retained their previous sizes and offsets.

The [extra flag cases](checked-flags.json) cost three more
instructions per write for one, two and seven flags. The largest
increase was 0.917% for one reused flag. All 34 writes of eight
or more flags improved on instructions. Allocation counts and
requested bytes held across all cases.
In each order, 26 primary operations rose slightly in instruction
count. The 52 extra short fixtures were unchanged, and two suffix
writes rose by three instructions each.

## Why test four writers?

The [trial archive](trials.json.gz) includes the diffs, instruction
counts, allocation measurements and preliminary timings. Each trial
started at `00ebee4`. We kept the existing 1% control limit.

- `batch` generalized the fixed-width macro. For one reused flag it
  added six instructions (+1.835%). Five short writes exceeded the
  limit, so we stopped before timing it.
- `guard` kept short inputs outside a dedicated eight-flag loop.
  In the small consumer, sizing nine doubles lost on CPU in the
  default release build. Sizing nine `fixed32` values lost with
  debug info. The latter ratios were 0.954 and 0.953 against the
  two invocations of the baseline. In that build, sizing 256 doubles
  also lost (0.942 and 0.945).
- `tail` returned the remaining slice to the common scalar loop.
  Sizing nine `fixed32` values still lost with debug info
  (0.976 and 0.972).
- `chunk` replaced the eight-way pattern match with a loop over
  eight values. It had the same instruction and allocation counts as
  `tail` on all 402 shared operations. The small consumer cleared
  the three short controls, so we ran the full comparison. Sizing
  256 doubles lost in the preliminary build with debug info
  (0.944 against both baselines). The small consumer does not
  exercise the boolean writer itself.

## Reproduce the comparison

Use Python 3.12 from the repo root to check the archived results.
`review.py` lists CPU losses by build and names every case that
missed 3×. The CSV gives absolute values and ratios. `trials.py`
checks all four preliminary trials.

```bash
study=docs/evidence/reflection-bool-write
python3 -B "$study/review.py"
csv=$(mktemp)
python3 -B "$study/review.py" --csv > "$csv"
python3 -B "$study/trials.py"
echo "CSV saved in $csv"
```

[The consumer](../reflection-packed-20261213/probe.rs) parses the
same `protoc` inputs in both libraries. It checks sizes and bytes
before timing already-built messages. The [locked peer](../reflection-person-20261207/consumer.lock)
uses `prost-reflect` 0.16.5 and Prost 0.14.4. These comparisons cover
reflection only. Generated bindings, gRPC and
the direct kernel have separate benchmarks.

- [Measurements](samples.json.gz) cover two full input orders and
  [a smaller consumer](../reflection-one-control/minimal.rs), all in
  release builds with debug info levels 0 and 1. The [driver](../reflection-fixed-write/measure.py)
  balances 12 rounds in three blocks. Each round runs the trial, the
  peer and two invocations of exactly the same original binary.
- A consistent CPU direction requires agreement in all three blocks
  against **both** original invocations within one build and order.
  Both writes must win in each full build and order. A consistent loss
  on flag sizing, empty sizing, the one-integer write, either nine-value
  size query, or any fresh or reused 256-value fixed32 or double write
  rejects the change. The smaller consumer checks the three short
  numeric controls. Keep the original writer if any gate fails.
- CPU and elapsed time come from batches. Per-call p50 and p99
  use 4,096 observations or 1,024 for deep inputs. Timing overhead
  matters for short operations. These results have no confidence intervals.
- [Before](current.json) and [after](checked.json) Callgrind counts
  cover 256 operations or 16 for deep inputs. [Allocation traces](checked.trace)
  record requests per operation. We collected both in separate runs of
  the debug-info build. The CSV joins them to both full timing builds.
  We require at least 2% fewer instructions on each target and at most
  1% extra on any control, with no extra allocation cost. This includes
  [20 flag lengths](../reflection-bool-length/flags.py), 52 extra short
  fixtures and [ten suffix cases](../reflection-packed-preflight/suffix.py)
  measured for instructions and allocations only.

Run [the local experiment](reproduce.sh) in a full checkout with
cached dependencies and several GiB of temporary space. Choose an
available CPU. We used a shared AMD EPYC 9V74 on x86-64 Linux,
Rust 1.100.0, GNU binutils, Valgrind 3.24.0, `protoc` 35.1,
Python 3.12 and protobuf 7.35.1.

```bash
CPU=2 bash docs/evidence/reflection-bool-write/reproduce.sh
```

## Compatibility checks

The [regression test](../../../tests/dynamic.rs) moves one true value
through 17 positions, covering two groups and a tail. Uniform and
alternating values alone can miss reordered bytes. It checks fresh
and appended bytes, predicted lengths and every split of a fixed buffer.
The trial passed all 64 dynamic tests. Both writers matched the locked
consumer, including the examples above. Google upb and Python agreed
on the 52 inputs, MessageSet and the 14 packed types.

At [`9cf0895`](https://github.com/mingley/pure-protobuf/commit/9cf0895b90d379f4fcfdfdf5c0e6fb6cb53792b7),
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

## Next comparison

**PK-18u** will time decoding the [same inputs](../reflection-packed-20261213/cases.py)
into owned messages with `DynamicMessage::parse_with_pool` and
`prost_reflect::DynamicMessage::decode`. Keep pool construction and
standalone descriptor compilation separate. Measure where a pooled
read spends time and allocates before choosing a reader optimization.
The [Person study](../reflection-person-20261207/pool-reuse/README.md)
already shows how to reuse a pool.

For another writer experiment, start from the saved patch with
`python3 -B docs/evidence/reflection-bool-write/trials.py chunk`.
First explain the reordered control losses. Repeating the same
benchmark until one run passes would overstate the evidence.
