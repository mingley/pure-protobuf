# Size a packed protobuf field before writing into a Rust slice

Use `DynamicMessage::serialized_len()` when you need to decide whether a
message fits in a fixed buffer. The result includes tags, length prefixes
and preserved unknown fields. Here the caller can retry with more space
if it gets `Ok(None)`. The unused bytes at the end stay untouched.

```rust
use pbrs::{DynamicMessage, Serialize, SerializeError};

fn write_if_fits<'a>(
    message: &DynamicMessage,
    buffer: &'a mut [u8],
) -> Result<Option<&'a [u8]>, SerializeError> {
    let Some(slot) = buffer.get_mut(..message.serialized_len()) else {
        return Ok(None);
    };
    let mut remaining = &mut *slot;
    message.encode(&mut remaining)?;
    debug_assert!(remaining.is_empty());
    Ok(Some(slot))
}
```

[Run this example](example.sh) on the fixtures below. If you have a
[growable buffer](../reflection-preflight/README.md), call `encode`
directly. Asking for the length first adds a pass over the values.

## What changed?

**PK-18n · local dev-loop · December 14, 2026.** The
[runtime change](https://github.com/mingley/pure-protobuf/commit/4d853cd569357ea551702626d0a5bafa7cf84012)
checks groups of eight values when sizing a packed `fixed32`, `sfixed32`,
`float`, `fixed64`, `sfixed64` or `double` field. This lets it add one
fixed count per matching group. `DynamicMessage::push` accepts any value.
At the first mismatch, the scalar loop counts the whole mixed group and
the rest of the list, skipping only values of the wrong type. A single
matching value always has a one-byte length prefix.

[The fixtures](../reflection-packed-20261213/cases.py) contain 256
fixed32 words from 0 to 255 or 256 doubles including negative zero.
The table gives instructions per `serialized_len()` call, rounded to
the nearest instruction. Every size query below took zero allocations.

| Field | Wire bytes | [Before](current.json) | [After](checked.json) | Reduction | [prost-reflect](peer.json) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed32 | 1,027 | 1,450 | 818 | 43.58% | 1,656 |
| Double | 2,051 | 1,459 | 827 | 43.32% | 1,659 |

- The length loop was inlined in `compute_size` for both
  [words](current-words.svg) and [doubles](current-double.svg).
  The new grouped helper accounts for 656 instructions per call,
  [80.2%](checked-words.svg) and [79.3%](checked-double.svg) of
  their respective totals.
- Reusing a vector for a **child** with 256 words also benefits from
  that size check. Instructions fell from 4,677 to 4,044, and the
  baseline took 1.119–1.138× as much CPU time. Writing the packed field
  **by itself** kept the same instruction count for both fresh and
  reused output. All [104 write counts and slice totals](checked.csv)
  matched [the baseline](current.csv).
- Both libraries wrote each target to a reused vector with zero
  allocations. [Fresh vectors](checked.trace) needed one request each,
  exactly the [peer](peer.trace) size. [Consumer text](frames.json)
  grew by 2,656 bytes in both builds. Six helper functions add 285
  bytes of code each. Their maximum stack pointer offset for unwinding
  is 24 bytes. The offset for `compute_size` stayed at 128 bytes.
  Total stack usage depends on the call chain.

## How close is this to 3×?

The [baseline](https://github.com/mingley/pure-protobuf/commit/38ca3afcbcc4a9fc907cb1d6cd6a2af5870bc30d)
is `current`. The updated runtime is `checked`. The comparison uses
`prost-reflect` 0.16.5 with Prost 0.14.4 as `peer`. These results cover
dynamic messages on one shared Linux host. Generated bindings, the
Google kernel and gRPC have independent targets.

Median CPU time for sizing 256 words fell from 82.55–82.68 ns to
49.96–53.10 ns across two builds. Doubles went from 82.98–83.70 ns to
50.34–53.18 ns. The table takes the median of 12 paired ratios in each
build, with the slower time in the numerator. **Neither reached 3×.**

| Size query | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Fixed32, old / new | 1.554–1.652 | 1.552–1.652 | 1.429 | 1.364–1.423 |
| Double, old / new | 1.562–1.658 | 1.558–1.657 | 1.429 | 1.370–1.549 |
| Fixed32, peer / old | 1.322–1.387 | 1.322–1.386 | 1.200–1.205 | 1.364–1.396 |
| Double, peer / old | 1.365–1.417 | 1.365–1.417 | 1.300 | 1.450–1.464 |
| Fixed32, peer / new | 2.174–2.183 | 2.171–2.182 | 1.714–1.721 | 1.858–2.049 |
| Double, peer / new | 2.119–2.323 | 2.117–2.321 | 1.857 | 1.988–2.261 |

In the [swapped and first-fixture runs](orders.json), old / new CPU
ranged from 1.549–1.663 for words and 1.501–1.729 for doubles.
The lowest p99 ratios were 1.316 and 1.121.

To count below, a case must reach 3× on CPU, elapsed time, p50 and
p99 in **every** four-round block of the original order, six blocks
across both builds.

| Cases reaching 3× | Before | After | Shared loop experiment |
| --- | ---: | ---: | ---: |
| Fresh output | 31 / 52 | 34 / 52 | 38 / 52 |
| Reused output | 42 / 52 | 42 / 52 | 42 / 52 |
| Size only | 21 / 52 | 21 / 52 | 21 / 52 |

The fresh count moved despite no change to the single packed field
writer. Even the old runtime had [38 fresh cases](../reflection-packed-preflight/README.md)
in the previous run with identical instruction counts. Treat these
threshold crossings as sensitive to timing.

## Where did it lose?

- **Short lists.** Size checks on nine words, nine doubles and the
  mixed nine-value fixture lost CPU time in all six blocks. Old / new
  CPU was 0.892–0.923, 0.943–0.951 and 0.940–0.944 respectively. The
  [cutoff comparison](cutoff.json.gz) tested delaying the group loop
  until 16 elements. This helped 15 words but still lost on nine
  words and nine doubles. Seven words took [212 instructions](two-block.json)
  at that cutoff, versus 195 at eight and 210 before.
- **One packed integer.** The [earlier loss](../reflection-packed-preflight/README.md#where-did-it-lose)
  remains open. This time the original order favored the old runtime
  in five of six blocks for `one/reuse`. Old / new median CPU was
  0.979 and 0.998. It reversed to 1.028 and 1.035 after the swap and
  split at 0.978 and 1.007 with that fixture first. The separate
  cutoff runs reproduced the loss in the original order (0.988 and
  [0.960](cutoff-repeat.json.gz)).
  This passes the guard across orders, with no change to instructions
  and median paired p50 and p99 ratios of 1.000 in each main order.
  The original order remains a concern.
- **Other losses.** Fresh output for 256 words and 256 booleans,
  sizing an empty child, depths two and four, a 16,384-byte child,
  eight and 15 words, and reusing a vector at depth eight lost CPU
  time in all six blocks. The [report](study.sh) lists every case
  below 0.95 in each build.
- **Rejected alternative.** Grouping inside the shared sizing and
  writing loop (`shape`, [patch](shape.patch)) reduced instructions
  for the two long writes too. It exceeded the 1% instruction limit
  in 20 primary operations, eight extra short cases and two suffix
  cases. The selected change peaked at +0.43% in both primary orders,
  +0.54% on the [52 short records](checked-wide.json) and 0% on the
  [ten suffix records](checked-suffix.json). No allocation count or
  requested byte total grew.

Revisit the change on any wire difference, extra allocation cost, a
control instruction increase above 1%, less than 2% instruction savings
on either target, or a repeatable single-integer CPU loss across orders.

## Check the stored data

From the repository root with Bash, GNU sed and Python 3.12, run the
following. [The checker](check.py) lists every miss and tests the
instruction and allocation limits. In [the CSV](study.sh),
`_over_fixed` divides each time by `checked`. Only the debug-info 1
rows include instruction and allocation data.

```bash
study=docs/evidence/reflection-fixed-length
python3 -B "$study/check.py"
python3 -B "$study/cutoff.py"
python3 -B "$study/cutoff.py" --repeat
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/reflection-length.csv
```

## Reproduce the measurement

Use a full git checkout with the [consumer's locked dependencies](../reflection-person-20261207/consumer.lock)
cached. These runs used Linux x86-64 on AMD EPYC 9V74, CPU 2, Rust
1.100.0, GNU binutils, Valgrind 3.24.0, `protoc` 35.1, Python 3.12
and protobuf 7.35.1. Choose an available core with `CPU` and run
from the repository root in Bash. Allow several GiB for build products
and Callgrind files.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fixed-length"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
before=38ca3afcbcc4a9fc907cb1d6cd6a2af5870bc30d
after=4d853cd569357ea551702626d0a5bafa7cf84012
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
bash "$study/study.sh" --prepare
for side in current shape checked; do
    source=("$before")
    if [[ $side == shape ]]; then source+=("$study/shape.patch"); fi
    if [[ $side == checked ]]; then source=("$after"); fi
    for script in "$base/build.sh" "$prior/trace.sh" "$fresh/emissions.sh" "$prev/release.sh"; do
        bash "$script" "$side" "${source[@]}"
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
    if [[ $side == checked ]]; then bash "$study/example.sh"; fi
done
python3 -B profile.py peer
bash "$study/flames.sh" current shape checked
python3 -B frames.py
python3 -B spread.py current checked shape peer
python3 -B "$study/../reflection-packed-preflight/suffix.py"
for debug in 1 0; do taskset -c "${CPU:-2}" python3 -B timing.py "$debug"; done
taskset -c "${CPU:-2}" python3 -B orders.py
python3 -B "$study/check.py" "$out"
python3 -B report.py "$out"
```

For the separate [cutoff check](cutoff.py), stay in the measurement
directory. It uses the same CPU and one release build, rotating all
six orders of three executables. It excludes the peer.

```bash
git -C "$study" diff "$before" "$after" -- ":(top)src/dynamic.rs" |
    sed -e '/^index /d' -e 's/items.len() >= 8 => grouped_fixed_len/items.len() >= 16 => grouped_fixed_len/' > two-block.patch
bash "$base/build.sh" two-block "$before" "$PWD/two-block.patch"
taskset -c "${CPU:-2}" python3 -B "$study/cutoff.py" --measure
```

### What was timed?

The [locked consumer](../reflection-packed-20261213/probe.rs) parses
identical canonical bytes once per library and checks both lengths and
encodings. It compares `serialized_len` with `encoded_len`, `serialize`
with `encode_to_vec` and `encode` with `encode` on cleared vectors with
enough capacity. Descriptor loading and parsing happen outside timing.

- [Two](samples-1.json.gz) [builds](samples-0.json.gz) differ in release
  debug information. A [balanced order](../reflection-preflight/timing.py)
  rotates all four executables over 12 rounds per build. Each row stores
  size, iterations, total CPU and elapsed time, then per-call p50 and p99.
  Times are in nanoseconds. Clock overhead matters for small messages.
- [Additional runs](orders.json) swap the `child-words` and `control-2-2`
  fixtures or move one target to the first fixture slot. Slot names in
  `-late.json` refer to the original order. The operations within a slot
  always run fresh, reused, then length. Each extra order has one
  four-round block per build.
- [Callgrind](../reflection-short/profile.py) records separate debug-info 1
  runs. Each JSON row gives size, total instructions, allocation requests
  per operation and requested bytes per operation. Divide instructions by
  256, or 16 for depth slots, including those reused for the extra
  [short records](../reflection-siblings/spread.py). The
  [allocator meter](../reflection-person-20261207/pool-reuse/meter.rs)
  checks that the storage is freed. An independent [trace](checked.trace)
  lists the sizes of individual requests for fresh vectors.

## Compatibility checks

[The test](../../../tests/dynamic.rs) tries an incorrect variant with the
same width at every position, checks all-invalid omission and crosses
the 128-byte prefix boundary. It checks every split of a chained sink
and adds a second field to exercise the multi-field size check. Other
tests cover groups, maps, MessageSet, unknown data and oversized output.
The [slice example](example.sh) checks an exact fit and
a spare byte on seven fixtures and a short buffer on the six nonempty ones.

Both Google Python backends (upb and pure Python) agreed on the 52 inputs
and all 14 packable types.
The runtime commit passed 463 focused tests, the standalone descriptor
consumer and 226 reflection-only tests on each of Rust 1.85.0 and 1.100.0.
[Google v35.1](conformance.json) passed twice in required mode and once
in recommended mode. Each pass had 5,631 binary/JSON and 909 text
successes through Edition 2023. The suite has no Edition 2024 cases.

In a clean checkout of the runtime commit, run the following from the
repository root. The [conformance script](../../../scripts/conformance.sh)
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

PK-18o will test handling a single trailing value directly after a
matching group. Compare nine words and nine doubles with both revisions
above. Preserve the scalar fallback for mixed groups, the 256-value
gains and the single-integer control. Check first-fixture times as well
as the original order. [The gap audit](../../gap-audit.md) tracks the
remaining kernel, generated binding and gRPC work.
