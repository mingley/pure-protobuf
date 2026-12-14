# Append a reflected protobuf message to a Rust vector

Use `DynamicMessage::encode` with a `Vec<u8>` you already own. It appends
the wire bytes after any data in the vector. If the vector can grow,
you can skip a separate call to `serialized_len()`. Here the caller
gets a slice of just the newly written bytes.

```rust
use pbrs::{DynamicMessage, Serialize, SerializeError};

fn append_message<'a>(
    message: &DynamicMessage,
    output: &'a mut Vec<u8>,
) -> Result<&'a [u8], SerializeError> {
    let start = output.len();
    message.encode(output)?;
    Ok(&output[start..])
}
```

This writes raw protobuf bytes. Save the boundary or add framing if
the receiver needs to distinguish several messages. To reuse the same
allocation for a new message, call `output.clear()` first. For a fixed
slice, [check that the message fits](../reflection-fixed-length/README.md).

The [executable example](example.sh) preserves
an existing prefix and checks the output against `protoc` for 256
`fixed32` values and 256 doubles. To construct the field dynamically,
see [checking field numbers before appending values](../reflection-fixed-tail/README.md).

To run just this example from a full checkout, use Bash, Rust, Python 3,
`protoc` 35.1 and the [cached dependencies](../reflection-person-20261207/consumer.lock).
This builds a separate consumer. It skips the benchmark suite.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fixed-write"
out="$(mktemp -d)/example"
bash "$study/../reflection-child/prepare.sh" "$out"
git archive 5162c3593303e0cc3cb1f2bb4a93364d68079e8e Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C "$out/probe/pbrs-0.2.4"
(cd "$out" && bash "$study/example.sh")
```

## Why keep the existing runtime?

**The proposed faster writer slowed a protected size query.** Use
the [append example](#append-a-reflected-protobuf-message-to-a-rust-vector)
with the regular crate. The performance patch below runs only in a
temporary consumer. The changes to the project are regression tests,
this guide and a replay of the measurements.

PK-18q compared the runtime at `5162c35` with eight local experiments
on December 14, 2026. The last trial, `payload`, cut about 21% of the
instructions from both long writes. Both used less CPU in every
four-round block in both builds and input orders. For one packed
integer, CPU improved consistently in five of six configurations
and was mixed in the sixth.

But in the original release build without debug info,
`serialized_len()` on nine doubles slowed from 12.37 to 12.88 ns.
The three before / trial CPU ratios were 0.989, 0.932 and 0.961.
Running the same baseline executable a second time gave 0.962,
0.930 and 0.968. Both comparisons favored the baseline in all three
blocks. The paired p50 and p99 ratios stayed at 1.000.

The other five configurations had mixed or faster results on this
query during the full run. On a separate [minimal replay](screen.json.gz),
both nine-value queries lost in the release build with debug info.
That gives another reason to keep this trial out of the runtime.
The cause remains open. The instruction count for this query stayed at
221 and no allocation was needed. [PK-18p](../reflection-one-control/README.md)
also found timing differences at the same instruction count for a
single integer.

## What changes in the writer?

A packed field needs a byte length before the first value. Multiplying
the element count by four or eight can produce the wrong length.
`DynamicMessage::push` accepts any `Value`, and a `Uint64` is skipped
even when it has the same width as a `Double`.

For one known field, the [writer](../../../src/dynamic.rs) already
checks the full size, including any unknown data, before touching the
output. The trial reuses the [size query's](../reflection-fixed-length/README.md)
check for groups of eight fixed-width values. At the first mismatch,
the scalar loop resumes at the **start** of that group. The writer
still checks each value as it emits blocks of eight or individual
scalars. For a single packed value the trial
also calls the scalar length function directly. That saves 21 of
306 instructions on a single `int32`. The general field loop and
fresh buffer allocation keep their earlier paths.

| Write into a reused vector | Before | Trial | `prost-reflect` | Trial change |
| --- | ---: | ---: | ---: | ---: |
| 256 `fixed32`, 1,027 bytes | [3,021](current-words.svg) | [2,389](checked-words.svg) | 7,248 | −20.92% |
| 256 `double`, 2,051 bytes | [3,026](current-double.svg) | [2,394](checked-double.svg) | 7,252 | −20.89% |

These are **instructions per operation**. The two native writers make
the [same 33 slice writes](checked.csv) per target and request no
allocations. Fresh output still requests one buffer of exactly 1,027
or 2,051 bytes and costs 3,172 or 3,550 instructions. A separate call
to `serialized_len` does extra work before either write.

Across the original 156 operations, 16 used fewer instructions and
seven used more. The largest increase was +0.190% on `words-15/reuse`.
The reordered run agreed.
The largest increase among the 52 additional short records was
+0.099% on `nested-2/reuse`. All ten records with suffix fields
were unchanged. Allocation counts and bytes held across all of these
checks.

The [release binaries](frames.json) each grew by 600 bytes of text.
The maximum x86-64 unwind offsets for `encode_one`, `encode_fields`,
`compute_size` and the six grouped helpers stayed at 176, 240, 128
and 24 bytes respectively. These offsets describe individual frames.
They don't estimate total stack usage during recursion.

## Does it reach 3×?

**Both long writes still miss 3×.** The table shows median CPU
nanoseconds per operation and paired ratios in the original order.
Ranges span two release builds. A ratio above one favors the trial.

| Operation | Before ns | Trial ns | Peer ns | Before / trial CPU | Peer / trial CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `words/reuse` | 191.80–192.11 | 153.98–158.43 | 415.15–420.14 | 1.202–1.229 | 2.658–2.721 | 2.654–2.719 | 2.476 | 2.547–2.693 |
| `double/reuse` | 185.46–189.90 | 156.03–159.54 | 430.25–432.04 | 1.125–1.256 | 2.740–2.847 | 2.738–2.848 | 2.503–2.506 | 2.665–2.781 |
| `one/reuse` | 22.55–22.87 | 20.27–21.56 | 140.21–145.92 | 1.082–1.102 | 6.847–6.968 | 6.845–6.966 | 5.000 | 4.402–4.415 |
| `words/fresh` | 213.55–214.33 | 214.17–220.14 | 420.02–431.38 | 0.987–0.996 | 1.904–1.991 | 1.904–1.990 | 1.870–1.874 | 1.952–2.081 |
| `double/fresh` | 232.32–238.55 | 227.93–234.37 | 462.17–481.66 | 0.995–1.031 | 1.996–2.062 | 1.995–2.061 | 1.880–1.934 | 1.890–1.943 |
| `words/length` | 49.85–53.06 | 49.85–49.96 | 109.39–109.94 | 0.998–1.064 | 2.183–2.205 | 2.183–2.205 | 1.729 | 2.113–2.120 |
| `double/length` | 50.31–53.21 | 50.42–53.20 | 113.39–113.62 | 0.946–1.054 | 2.130–2.240 | 2.130–2.236 | 1.857 | 1.981–2.268 |
| `words-9/length` | 12.52–12.67 | 12.22–12.48 | 69.05–70.60 | 1.017–1.027 | 5.617–5.765 | 5.608–5.764 | 2.667 | 3.226–3.403 |
| `double-9/length` | 12.37–12.88 | 12.33–12.88 | 71.65–71.99 | 0.961–1.045 | 5.581–5.789 | 5.578–5.786 | 2.700 | 3.098–3.871 |

`words` and `double` contain 256 elements each. The last four
columns compare `prost-reflect` with the trial. CPU and elapsed
come from batches. The last two columns compare per-call latency.

| Cases at 3× in every block | Original before | Original trial | Reordered before | Reordered trial |
| --- | ---: | ---: | ---: | ---: |
| fresh | 32/52 | 32/52 | 33/52 | 32/52 |
| reuse | 42/52 | 42/52 | 42/52 | 42/52 |
| length | 20/52 | 21/52 | 20/52 | 19/52 |

The per-case results vary with input order. For example, the
256-double size query lost CPU time in every block of both full
default-release runs and in the minimal build with debug info.
In the original order, reused output for nine doubles and sizing
fifteen doubles lost against both baselines throughout **both** builds.
No operation met that same loss condition in the reordered run.
The report below lists all cases that missed 3×.

These are local development results on one shared host. They cover
dynamic reflection. Generated bindings, direct kernel calls and gRPC
need separate comparisons.

## Which alternatives failed?

[PK-18n](../reflection-fixed-length/README.md#where-did-it-lose)
had already rejected a shared loop that exceeded the 1% limit on
30 operations. This time we compared smaller changes to the same
writer, with the [earlier tail shortcut](../reflection-fixed-tail/README.md)
left out.

- `shared` enabled group checks in the general field loop too.
  `sized` factored out the selection. `cutoff` raised the threshold
  to sixteen values. All three added 1.466% to `expanded/fresh`.
- `local` confined grouping to the one-field writer. `per_sink`
  kept the same instruction counts behind a private wrapper, but
  compiled a second set of six helpers. The binary grew by 2,144
  bytes. Despite 21% fewer instructions on both long writes, the
  nine-double size query lost CPU time throughout the default
  release build. The baseline / trial ratios were 0.919, 0.951
  and 0.948 in the original, reordered and minimal consumers.
  The second baseline agreed in all nine blocks. We rejected it.
- `unified` shared the six compiled helpers across output sinks.
  The nine-value losses cleared. In the minimal consumer with debug
  info, the single-integer write lost in every block against both
  baselines (0.952 and 0.934). Clippy also rejected the explicit
  `unreachable!` fallback in that private dispatcher.
- `single` avoided loop setup for one value. The one-integer screen
  improved, but the nine-double size query lost in the minimal
  consumer with debug info (0.955 and 0.974). This version stopped
  at that screen.
- `payload`, the final trial, also handles the single value directly.
  It shares the existing size function by asking it to omit the
  header on long fixed-width writes. This removes the extra type
  dispatcher. In the preliminary minimal screen all three controls
  were mixed or faster. The separate 256-double size query lost in
  the build with debug info (0.941 and 0.939).

[Inspect the patches and measurements](trials.json.gz) with
`python3 -B "$study/trials.py"`. Append a name such as `per_sink`
to print a unified diff against `5162c35`. The first four patches have
primary instruction and allocation counts. `per_sink` and `unified`
also include full timings, extra fixtures and frame reports. See
[samples.json.gz](samples.json.gz) for the full `payload` run.

## How to check a result

From the repository root, inspect every case with Python 3.12. No
Rust build is needed to read the stored results.

```bash
study=docs/evidence/reflection-fixed-write
python3 -B "$study/check.py"
python3 -B "$study/check.py" --csv > /tmp/pbrs-fixed-write.csv
python3 -B "$study/trials.py"
```

- The [consumer](../reflection-packed-20261213/probe.rs) parses the
  same `protoc` fixtures into both dynamic types. It checks bytes
  and lengths outside timing. Fresh vectors, reused vectors and
  size queries are separate operations. The peer is `prost-reflect`
  0.16.5 with Prost 0.14.4. See the [lockfile](../reflection-person-20261207/consumer.lock).
- The [timing driver](measure.py) rotates through 12 rounds per
  [consumer and build](samples.json.gz). Each four-round block balances
  process order. `base` and `repeat` invoke the same unmodified binary.
  `peer` uses that binary's `prost-reflect` path. `trial` uses the
  candidate. `.0` and `.1` mean release with debug info levels 0 and 1.
  `reordered` swaps five pairs of fixtures. The [minimal consumer](../reflection-one-control/minimal.rs)
  exercises just one integer write and four size queries.
- Each timing row holds bytes, iterations, batch CPU and elapsed
  nanoseconds, then p50 and p99 from 4,096 separately timed calls
  (1,024 in depth cases).
  Clock overhead matters for short calls. Compare medians of paired
  ratios. A consistent CPU direction requires the same sign in all
  three blocks against **both** baseline invocations in that
  configuration. This descriptive test gives no confidence interval.
- [Callgrind](../reflection-short/profile.py) and the [allocator](../reflection-person-20261207/pool-reuse/meter.rs)
  run separately on debug-info 1 builds of the full program. Each
  cost row holds encoded bytes, batch instructions, requests and
  requested bytes per call. Divide instructions by 256, or 16 for
  depth cases. The CSV joins these counts to both timing builds.
  The [slice counts](current.csv) exclude individual byte writes
  and allocator copies.
- Require ≥2% fewer instructions on each target and ≤1% extra
  instructions on every control. Reject extra allocation cost or
  repeatable CPU losses on one packed integer or either nine-value
  size query. Count a 3× case only if **every** four-round block
  in both builds reaches 3× on CPU, elapsed, p50 and p99.

## Reproduce the measurement

Use a full checkout with the locked consumer dependencies cached.
The measured host ran Linux x86-64 on an AMD EPYC 9V74 with Rust
1.100.0, GNU binutils, Valgrind 3.24.0, `protoc` 35.1, Python 3.12
and protobuf 7.35.1. Run from the repository root in Bash. Pick
an available core using `CPU` and allow several GiB for temporary
builds and Callgrind output.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fixed-write"
consumer="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
before=5162c3593303e0cc3cb1f2bb4a93364d68079e8e
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$consumer/prepare.sh" "$out"
cd "$out"
python3 -B "$study/trials.py" payload > "$out/payload.patch"
bash "$study/prepare.sh"
for side in current checked; do
    revision=("$before")
    if [[ $side == checked ]]; then revision+=("$out/payload.patch"); fi
    for script in "$consumer/build.sh" "$prior/trace.sh" "$fresh/emissions.sh" \
                  "$prev/release.sh" "$study/minimal.sh"; do
        bash "$script" "$side" "${revision[@]}"
    done
    if [[ $side == current ]]; then
        for backend in upb python; do
            PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$consumer/check_inputs.py"
        done
    fi
    bash "$consumer/check_consumer.sh"
    bash "$study/../reflection-packed-child/packed.sh"
    bash "$fresh/wrappers.sh"
    bash "$prev/example.sh"
    bash "$study/../reflection-fixed-length/example.sh"
    bash "$study/../reflection-fixed-tail/example.sh"
    bash "$study/example.sh"
done
python3 -B profile.py peer
bash "$study/flames.sh" current checked
python3 -B frames.py
python3 -B spread.py current checked peer
python3 -B "$study/../reflection-packed-preflight/suffix.py"
python3 -B "$study/measure.py" profile
taskset -c "${CPU:-2}" python3 -B "$study/measure.py" screen
taskset -c "${CPU:-2}" python3 -B "$study/measure.py" time
python3 -B "$study/check.py" "$out"
```

## Compatibility checks

The [wire tests](../../../tests/dynamic.rs) check mismatches at every
position for all six fixed-width types. The new test skips a `Uint64`
in the second group of doubles. It checks both a 120-byte payload and
the 128-byte payload after appending one more double. Every possible
split in the chained sink must preserve the unknown suffix. Single
varints include all eight kinds and compare `int32(-1)` with
`sint32(-1)`, which take ten bytes and one byte respectively.

At [`ddb536d`](https://github.com/mingley/pure-protobuf/commit/ddb536db93f58bee1e26c2459863fcb1e1b4face),
465 focused tests and the standalone descriptor consumer passed.
The `reflect`-only runs passed 228 tests each on Rust 1.85.0 and 1.100.0.
The [source](../../../src/dynamic.rs) is unchanged from `5162c35`.

The pinned [Google v35.1 run](conformance.json) passed twice in required
mode and once in recommended mode. Each run included 5,631 binary/JSON
and 909 text cases through Edition 2023. Edition 2024 remains a separate gap.
Run these checks on the tested source. The [conformance script](../../../scripts/conformance.sh)
can build its pinned Google runner on first use.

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

**PK-18r** will profile `DynamicMessage::serialize` on the two
256-value inputs. It creates a fresh vector and calls `write_with`
directly, so changes to `encode_one` leave its 3,172 and 3,550
instructions untouched. Test whether grouping can preserve one
exact allocation without slowing unpacked fields, short values or
the reused writer. Keep the same byte checks and both consumers.
