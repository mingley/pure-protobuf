# Choosing an output buffer for Rust protobuf reflection

If you write many independent `DynamicMessage` values, reuse a buffer
when the caller can release each result before the next write.
[Clear the vector before calling `encode`](../reflection-preflight/README.md).
On two mixed messages the current writer needed **zero allocation
requests** with enough capacity and **four** for a new `Vec<u8>`.
Choose `serialize()` when you need a separately owned result.

**PK-18l, December 14, 2026.** We kept the writer on
[`e159c22`](https://github.com/mingley/pure-protobuf/tree/e159c221960596295b030155814c534ac053846a).
Two experiments made one fewer allocation on the mixed messages. Both
added work to shorter records. The patches here are for local experiments.

## Read the results without compiling Rust

Run these commands from the repo root with Python 3.12, Bash and GNU sed.

```bash
study=docs/evidence/reflection-pair
python3 -B "$study/check.py"
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/reflection-pair.csv
```

[`check.py`](check.py) prints the cases below 3× and checks per-write
allocation traces, short records, output slices, alternate orders and
the two extra suffix cases. [`study.sh`](study.sh) checks the saved
timings and produces 1,248 data rows with `--csv`. The CSV uses `pair`
as the denominator for `_over_fixed`. Callgrind instruction counts and
allocator totals appear once per operation, on the debug-info 1 rows.

## Which cases met the target?

These are **local dev-loop** results for the
[reflection consumer](../reflection-packed-20261213/probe.rs). We
compared the same parsed values against `prost-reflect` 0.16.5 and
Prost 0.14.4. A case counts only if the peer took at least three times
as long on CPU, elapsed time, p50 and p99 in each of six four-round
blocks across both builds. Each column covers 52 inputs.

| Writer | New vector | Reused vector | Size only |
| --- | ---: | ---: | ---: |
| [Current](current.json) | 35 | 41 | 21 |
| [Pair adjacent packed fields](pair.patch) | 24 | 40 | 21 |
| [Check the first two fields](direct.patch) | 33 | 41 | 21 |

Even the current writer missed the target on every operation for the
256 fixed32 words, 256 signed ZigZag integers, 256 doubles and the
16 KiB child. On fresh output the CPU ratio was 2.30–2.31× for the
256-word child and 2.09–2.15× for the 16 KiB child. The
[previous run](../reflection-siblings/README.md) counted 32, 41 and 20
on the old baseline. These builds and runs differ. Use the same-run
comparisons here for the two patches. Generated messages, the Google
kernel and gRPC each have separate targets.

## What did pairing change?

The [mixed records](../reflection-short/inputs.py) start with three
packed IDs, then fixed32 words, doubles, two flags and a short string.
The first three fields fill the vector. The last eight bytes trigger
another growth. These are the sizes of the allocator requests for a
new vector, including reallocations. Their sum measures requested bytes.
Peak memory, retained capacity and copies inside the allocator need
separate measurements.

| Values per fixed-width field | [Current](current.trace) | [Pair](pair.trace) | [Direct](direct.trace) | [Peer](peer.trace) |
| --- | --- | --- | --- | --- |
| 15 | 14 → 76 → 198 → 396 | 76 → 202 → 404 | 76 → 198 → 396 | 206 |
| 16 | 14 → 80 → 211 → 422 | 80 → 215 → 430 | 80 → 211 → 422 | 219 |

- **Pair** keeps one packed field's measured payload length, items
  and writer until it can reserve both fields at once. It flushes
  pending data before another field type or unknown bytes. The
  second pair combines the doubles and flags. The string still needs
  more space. Total requests fell by only two bytes on each target.
- **Direct** considers only the first two stored fields. Both must
  have nonempty packed output. The first encoded field must occupy at
  least eight bytes and the second must be at least as large. It then
  allocates a vector for their combined size. Otherwise it uses ordinary
  growth. This patch also forces inlining of the shared field writer.
  Results apply to the whole patch. Both trials size each packed
  payload once per fresh write and keep the existing child handling.

### Why exact sizes can cost more

Consider 14 bytes of IDs and six bytes for one word. Ordinary growth
requests 14 then 28 bytes. That leaves room for eight trailing bytes.
Reserving 20 bytes at once leaves no space. The suffix triggers a
40-byte allocation. The call count stays at two while total requests
rise from **42 to 60 bytes**. The two new [controls](suffix.py) ran
through the same public APIs. Direct fell back on both.

| Output | Current | Pair | Direct | Peer |
| --- | ---: | ---: | ---: | ---: |
| 28 bytes, flags and label after one word | 42 | 60 | 42 | 28 |
| 15 bytes, code after two words | 24 | 39 | 24 | 15 |

On the eight [earlier trailing-field controls](trailing.json), neither
trial increased the allocation count or total bytes requested. The [two shorter cases](suffix.json) isolate
how a later append can undo the benefit of joining allocations.

## Why neither patch ships

The acceptance rule in [PK-18l](../../plan/world-class/tasks.json)
requires a win on the mixed writes with no increase over 1% in
instructions on any control and no extra requests or requested bytes.
The table counts operations that exceeded each limit.

| Comparison | Pair, instructions | Pair, allocations | Direct, instructions | Direct, allocations |
| --- | ---: | ---: | ---: | ---: |
| Original order, 156 operations | 28 | 3 | 18 | 0 |
| 256-word child last, 156 operations | 30 | 3 | 18 | 0 |
| [Short records](../reflection-siblings/spread.py), 52 fresh writes | 52 | 1 | 50 | 0 |

For 15 elements in the original order, the [current profile](current.svg)
counts 3,372 instructions per write. [Pair](pair.svg) rose to 3,418.
[Direct](direct.svg) fell to 3,171. Direct saved 328 allocator
instructions and added 127 elsewhere. At 16 elements it saved 328
allocator instructions and added 126 elsewhere. Direct
raised the instruction count for one word and one double with the same
IDs, flags and label by 13.15%. It kept the three allocations and
98 requested bytes. Its largest increase on the short records was
26.72% for nine packed fields with one value each.

### How much did callers gain or lose?

Ratios divide the numerator's time by the denominator's time.
**Above one favors the denominator.** Each range spans two release
builds in the original fixture order. Each build uses the median of
12 paired ratios. See [the other orders](orders.json) and
[raw samples with](samples-1.json.gz) and [without](samples-0.json.gz)
debug information.

| Fresh output | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| 15, peer / current | 4.014–4.118 | 4.013–4.117 | 3.657–3.810 | 3.794–3.811 |
| 16, peer / current | 4.067–4.223 | 4.066–4.223 | 3.708–3.855 | 3.865–3.907 |
| 15, current / Pair | 0.937–0.988 | 0.937–0.988 | 0.952–0.995 | 0.917–1.000 |
| 16, current / Pair | 1.057–1.080 | 1.056–1.079 | 1.061–1.105 | 1.050–1.051 |
| 15, current / Direct | 1.055–1.068 | 1.055–1.068 | 1.000–1.053 | 0.995–1.025 |
| 16, current / Direct | 1.077–1.104 | 1.078–1.104 | 1.053 | 1.050–1.093 |
| 1, current / Direct | 0.855–0.890 | 0.855–0.890 | 0.867 | 0.816–0.930 |

Running each target first in a fresh process gave current / Direct
CPU ratios of 1.040–1.051 and 1.058–1.061. The 15-element p99 ratio
went as low as 0.931. With the child last the 15-element CPU ratio was
1.064–1.080. Timing includes scheduler and clock noise. Very short
operations can tie at the available clock resolution.

- The [slice counters](current.csv) matched [Pair](pair.csv) and
  [Direct](direct.csv) for all 104 writes. At 15 elements there were
  18 payload writes totaling 192 bytes. At 16 elements there were
  seven totaling 206. This excludes individual byte writes.
- [GNU size and frame data](frames.json) show that the executable's
  text size grew by 6,000 bytes with Pair and 15,800 with Direct on
  both builds. The maximum canonical frame address offset in
  `serialize` was 528, 240 and 176 bytes respectively for current,
  Pair and Direct. Helpers have their own frames. These offsets do
  not measure peak stack consumption.

## Reproduce the experiment

Use a full git checkout with the [locked consumer dependencies](../reflection-person-20261207/consumer.lock)
available locally. These runs used Linux x86-64, AMD EPYC 9V74, logical
CPU 2, Rust 1.100.0, Valgrind 3.24.0, GNU binutils, `protoc` 35.1 and
Python 3.12 with protobuf 7.35.1. Set `CPU` to an available CPU.
Run the following in Bash from the repository root. Allow several GiB
of disk space for Callgrind output and release builds.

```bash
set -euo pipefail
study=$PWD/docs/evidence/reflection-pair
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
rev=e159c221960596295b030155814c534ac053846a
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
bash "$study/study.sh" --prepare
for side in current pair direct; do
    patch=()
    if [[ $side != current ]]; then patch=("$study/$side.patch"); fi
    for build in "$base/build.sh" "$prev/release.sh" "$fresh/emissions.sh" "$prior/trace.sh"; do
        bash "$build" "$side" "$rev" "${patch[@]}"
    done
    if [[ $side == current ]]; then
        for backend in upb python; do
            PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$base/check_inputs.py"
        done
    fi
    bash "$base/check_consumer.sh"
    bash "$study/../reflection-packed-child/packed.sh"
    bash "$fresh/wrappers.sh"
done
python3 -B profile.py peer
bash "$prior/flames.sh" current pair direct
python3 -B frames.py
taskset -c "${CPU:-2}" python3 -B timing.py 1
taskset -c "${CPU:-2}" python3 -B timing.py 0
taskset -c "${CPU:-2}" python3 -B orders.py
python3 -B trailing.py
python3 -B "$study/suffix.py"
python3 -B "$prior/spread.py" current pair direct
python3 -B "$study/check.py" "$out"
python3 -B report.py "$out"
```

The consumer checks canonical bytes before measuring any operation.
Each round runs four fresh processes. Each side occupies each
position once per four-round block. The two builds use release debug
levels 1 and 0. Individual timings include the clock. The
[orders driver](../reflection-siblings/orders.py) also moves each
mixed case to the first slot in a fresh process and exchanges the
256-word child with the final short control. It runs four rounds per
alternate order and build. The cgroup throttle counter stayed flat
during the timed runs. This VM had no dedicated CPU reservation.

Callgrind measures the debug-info 1 release build. Divide instruction
totals by 256, or 16 for the depth slots. The [short-record
screen](../reflection-siblings/spread.py) uses those same slots in
the same order on all sides. Allocator attribution counts an instruction
once if one of up to 12 recorded callers was an allocator function.
A separate instrumented build counts 64 writes and checks that all
requested bytes were released. A [single-write trace](../reflection-siblings/trace.sh)
cross-checks each of the 52 fresh totals. These measurements cover
writing and disposal of the result. Parsing is outside the timed batch.

### Check wire compatibility

The [extra tests](probe.patch) exercise wrong variants in either
position, a two-byte packed length, an untyped sibling and an unknown
varint. Every split position in a chained output buffer must preserve
the bytes. For each trial, start in a disposable checkout of `e159c22`
with `study` pointing at this directory in the newer checkout.

```bash
set -euo pipefail
git apply "$study/probe.patch"
cargo test --locked -p pbrs --test dynamic reflected_packed
for side in pair direct; do
    git apply "$study/$side.patch"
    cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge \
        --test depth --test conformance_json_output --test differential_binary \
        --test runtime --test google_shared
    git apply -R "$study/$side.patch"
done
```

Each trial passed all 436 focused tests. On the clean source at
`e159c22`, 283 library and dynamic tests passed. Reflection-only
builds passed 225 tests on each of Rust 1.85.0 and 1.100.0.
[Google v35.1 conformance](conformance.json) passed twice in required
mode and once in recommended mode through Edition 2023. Each run
recorded 5,631 binary/JSON and 909 text successes without failures or
skips. Those conformance results apply only to the unchanged source.

Recheck the unchanged source from a clean checkout of the base commit.

```bash
cargo test --locked -p pbrs --lib --test dynamic
cargo +1.85.0 test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cargo deny --offline --locked --workspace check
bash scripts/conformance.sh
```

## Next experiment

For a single packed field, [`DynamicMessage::encode`](../../../src/dynamic.rs)
checks the total size before writing to the caller's sink. It sizes
the packed payload again while writing the field. The [current
measurements](current.json) show where to test reusing the first result.

| 256 values | Fresh instructions | Reused instructions | Size instructions | Peer CPU / current on reuse |
| --- | ---: | ---: | ---: | ---: |
| ZigZag signed 64-bit integers | 10,317 | 14,341 | 4,274 | 1.775–1.780× |
| Fixed32 words | 3,172 | 4,372 | 1,450 | 1.491–1.496× |

Neither reused case allocated. PK-18m will test keeping the computed
length and matching writer through preflight for one packed field.
Retain the same size check before emitting bytes. Keep empty and
mismatched variants, mixed fields, unknown data and nested messages
as controls. The difference between fresh and reused work does not
establish how much time a single sizing pass could save.
