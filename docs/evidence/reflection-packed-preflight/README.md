# Write a packed protobuf field into a reusable Rust buffer

If you send many `DynamicMessage` values and can reuse storage, keep a
`Vec<u8>`, call `buffer.clear()` between messages and then call
`message.encode(&mut buffer)?`. [See the complete example](../reflection-preflight/README.md).
The method appends to existing bytes. A fixed slice still needs room for
`message.serialized_len()` bytes. Use `serialize()` for a newly owned result.

**PK-18m · December 14, 2026 · local dev-loop.** The
[updated writer](https://github.com/mingley/pure-protobuf/commit/8adb79c8b4d9f3c37887f2b5cb5cfc922ae68cfd)
reuses the payload length from the size check when the only stored field
is packed. No changes to your schema, generated code or calls are needed.
The check includes preserved unknown data and still happens before
anything reaches the sink. No length survives the call.

## Check the results without a Rust build

From the repo root, use Python 3.12, Bash and GNU sed.

```bash
study=docs/evidence/reflection-packed-preflight
python3 -B "$study/check.py"
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/packed-write.csv
```

[The checker](check.py) lists missed cases, alternate orders and
instruction or allocation regressions. [The CSV driver](study.sh) reports
absolute times and paired ratios for all 156 operations. The denominator
for `_over_fixed` is `checked`. Cost columns appear only on the debug-info 1
rows. In the data, `current` is the [baseline at cd95671](https://github.com/mingley/pure-protobuf/commit/cd9567181cc4b7816611c26101da837e28d6b249),
`checked` is the new writer, `shape` is an [experimental control](shape.patch),
and `peer` is `prost-reflect` 0.16.5 with Prost 0.14.4.

## What improved?

The [fixtures](../reflection-packed-20261213/cases.py) hold 256 signed
64-bit ZigZag values from −128 to 127 or 256 fixed32 words from 0 to
255. We expected a single length pass to reduce the work of appending
to a vector with enough capacity. Both sides reused their allocation.

| Reused output | Wire bytes | [Old instructions](current.json) | [New instructions](checked.json) | Change | [Peer instructions](peer.json) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Signed deltas | 387 | 14,341 | 10,175 | −29.05% | 19,417 |
| Fixed32 words | 1,027 | 4,372 | 3,021 | −30.90% | 7,248 |

The packed writer and its callees accounted for 40.3% of instructions
[before](current-sint.svg) and 56.8% [after](checked-sint.svg) for the
signed values, with the same number of instructions inside that writer.
For words the share went from [33.4%](current-words.svg) to
[48.4%](checked-words.svg). The total fell because the second size pass
disappeared. The new path also resolves the descriptor once.

- The [output counters](checked.csv) matched [the baseline](current.csv)
  on all 104 writes. The signed case emitted 129 slices totaling 258 bytes,
  and the words case 33 totaling 1,026 bytes. The counters exclude
  individual bytes and allocator-internal copies.
- Reusing a vector took zero allocation requests on both targets.
  [Fresh output](checked.trace) used one request per target, exactly
  the wire size, as did the [peer](peer.trace). The fresh and size-only
  paths retained their instruction counts on both inputs.
- [GNU size and frame records](frames.json) show **15,796 more text
  bytes** for the consumer in each build. The dispatch was inlined.
  The maximum stack pointer offset used for unwinding was 176 bytes in
  `encode_one` and 240 bytes in `encode_fields`, versus 240 bytes in
  the original `encode`. These offsets describe individual functions.
  Peak stack usage depends on the call chain.

## How close is this to 3×?

The [consumer](../reflection-packed-20261213/probe.rs) parsed the same
canonical bytes into each library's dynamic type. It checked sizes and
output before timing. The table divides the first writer's time by the
second's. Higher ratios favor the second writer. Each range covers the
median of 12 paired runs in each of two release builds.

| Reused output | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Signed, old / new | 1.453–1.472 | 1.453–1.472 | 1.431 | 1.424 |
| Words, old / new | 1.431–1.504 | 1.431–1.503 | 1.424–1.443 | 1.379 |
| Signed, peer / old | 1.763–1.772 | 1.763–1.772 | 1.754–1.766 | 1.788–1.809 |
| Words, peer / old | 1.483–1.496 | 1.483–1.496 | 1.452–1.469 | 1.601–1.619 |
| Signed, peer / new | 2.578–2.595 | 2.578–2.595 | 2.528 | 2.547–2.605 |
| Words, peer / new | 2.182–2.233 | 2.181–2.233 | 2.080–2.105 | 2.232–2.256 |

**Both targets still miss 3×.** In the [alternate orders](orders.json)
the old / new CPU ratio was 1.447–1.487 for signed deltas and
1.356–1.537 for words. The lowest p99 ratios were 1.274 and 1.265.

One case counts toward 3× only if the peer took at least three times
as long on all four measures in each of six four-round blocks across
the two builds in the original order. These are dynamic messages.
Generated bindings, the Google kernel and gRPC have separate targets.

| Cases meeting 3× | Baseline | New writer | Experimental control |
| --- | ---: | ---: | ---: |
| Fresh writes | 37 / 52 | 38 / 52 | 37 / 52 |
| Reused writes | 39 / 52 | 42 / 52 | 41 / 52 |
| Size only | 21 / 52 | 21 / 52 | 21 / 52 |

Reused writes gained `child-empty`, `short` and `words-17`. The ten
remaining misses were the empty message, six long lists, a child of
256 words and two large children. Only `encode` changed. A fresh
timing moved above 3× despite unchanged instructions. Treat that
difference as sensitive to layout and timing.

### Where did it lose?

- With a single packed `int32` equal to 1, median CPU per reused write
  rose from 21.46 to 22.63 ns with debug info and from 21.37 to
  23.73 ns without it. All six paired blocks favored the old writer,
  even though instructions fell 14.52%. A single double also lost
  CPU time in both builds. [The report](study.sh) lists every
  baseline / new CPU ratio below 0.95.
- The [experimental control](shape.patch) routes the single child
  through the shared child callback. The selected code writes that
  child's header and body directly. Both versions passed the original
  156 operations and the alternate order. The [control](shape-wide.json)
  exceeded the 1% instruction limit on 36 additional operations,
  including +2.76% on a packed value followed by a child. It also
  exceeded the limit on one [suffix operation](shape-suffix.json).
  Code generation differed even for callers outside the new path.
- The new writer's largest instruction increase was 0.54% in either
  original or swapped order, 0.76% for the [52 short records](checked-wide.json)
  and 0.47% for the [ten suffix controls](checked-suffix.json).
  Each extra record covered fresh, reuse and size. No allocation count
  or requested byte total grew. Revisit the change on any wire mismatch,
  new allocation cost, instruction increase over 1% on a control or
  instruction reduction under 2% on either target on the pinned build.

## Reproduce the measurement

Use a full git checkout with the [consumer's locked dependencies](../reflection-person-20261207/consumer.lock)
cached. These runs used Linux x86-64 on AMD EPYC 9V74, CPU 2, Rust
1.100.0, GNU binutils, Valgrind 3.24.0, `protoc` 35.1, Python 3.12
and protobuf 7.35.1. Choose an available core with `CPU` and run
from the repository root in Bash. Allow several GiB for build products
and Callgrind files.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-packed-preflight"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
prior="$study/../reflection-siblings"
before=cd9567181cc4b7816611c26101da837e28d6b249
after=8adb79c8b4d9f3c37887f2b5cb5cfc922ae68cfd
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
done
python3 -B profile.py peer
bash "$study/flames.sh" current shape checked
python3 -B frames.py
python3 -B spread.py current checked shape peer
python3 -B "$study/suffix.py"
for debug in 1 0; do taskset -c "${CPU:-2}" python3 -B timing.py "$debug"; done
taskset -c "${CPU:-2}" python3 -B orders.py
python3 -B "$study/check.py" "$out"
python3 -B report.py "$out"
```

- [Timing](../reflection-preflight/timing.py) rotates four processes in
  each of 12 rounds per release build. Each side occupies each position
  once per four-round block. The [debug 1](samples-1.json.gz) and
  [debug 0](samples-0.json.gz) files store batch CPU and elapsed totals
  with their iteration counts, then per-call p50 and p99 in nanoseconds.
  The per-call timings include clock overhead. This VM shared the CPU.
- [Callgrind](../reflection-short/profile.py) counts instructions
  in a separate debug-info 1 release process. Divide each raw total by
  256, or by 16 in the depth slots. The [short records](../reflection-siblings/spread.py)
  reuse these same slots. The [allocator meter](../reflection-person-20261207/pool-reuse/meter.rs)
  counts requests and requested bytes over 64 operations, checks all
  bytes were released and reports per-operation results. An independent
  [trace](../reflection-siblings/trace.sh) cross-checks fresh writes.
- The [order driver](../reflection-siblings/orders.py) runs a four-round
  block in each build for each additional order. It swaps `child-words`
  and `control-2-2`, or swaps a target with the empty first input. The
  first fixture still runs its fresh write before reuse. The `-late`
  files use slot names. [The checker](check.py) accounts for this swap.

## Check wire compatibility

The [public tests](../../../tests/dynamic.rs) append after a byte already
in the buffer and check every split in a chained sink. They cover a
wrong variant that produces no packed output, signed payloads of 127
and 128 bytes with unknown data, lone groups, maps, untyped values,
nested records and MessageSet. The oversized case shares one `bytes`
value across 4,096 entries. Both the single repeated bytes field and
its enclosing message reject the size before touching the sink.

On the writer commit the focused suite passed 463 tests. The standalone
descriptor consumer passed and reflection-only builds passed 226 tests
on each toolchain. Both Google Python implementations (upb and pure
Python) agreed on the 52 fixtures and all 14 packable types.
[Google v35.1](conformance.json) passed twice in required mode and once
in recommended mode, with 5,631 binary/JSON and 909 text successes per
pass through Edition 2023. This run has no Edition 2024 cases.

Run the following in a clean checkout of the writer commit from the
repo root. The [conformance script](../../../scripts/conformance.sh)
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

For a packed field with 256 fixed32 values, a length check alone took
1,450 instructions versus 1,656 for the peer. CPU ratios were
1.32–1.36× for words and 1.35–1.37× for doubles. PK-18n will test
counting matching fixed-width values in groups. A caller can pass the
wrong variant to `DynamicMessage::push`. Multiplying the total number
of values by the field width would give [incorrect lengths](../reflection-packed-20261213/README.md).
Test a mismatch in every position, including the tail, and track the
one-value CPU loss separately.
