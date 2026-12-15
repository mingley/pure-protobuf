# Faster decoding for long runs of repeated strings

**December 15, 2026 · local dev-loop · [All ten cases](#standard-sx-results) · [Replay](#replay-and-reproduce)**

Decoding the 128 strings in the SX fixture took **3.20–3.26 µs** with
the new generated parser against **4.84–4.86 µs** for Prost 0.14.6.
The ratio went from [1.05× in the previous run](../sx-strings-decode/README.md#standard-sx-recheck)
to **1.48–1.52×**. This comparison uses the Rust drivers and
[reconstructed SX fixtures](../sx-codec/README.md#reproduce-and-interpret)
on one shared Linux host.

## Standard SX results

At [`a41a88d`](https://github.com/mingley/pure-protobuf/commit/a41a88d0974be131138bcfa569e9000f0ac12b31),
pbrs led in all 60 paired repeats. Each time is the median of three
runs in that order. The ratio is Prost time divided by pbrs time.
Decode parses and drops a new message. Encode reuses the parsed
message and output buffer.

| Message | Operation | [pbrs first](pbrs-first.jsonl) pbrs / Prost ns | Ratio | [Prost first](prost-first.jsonl) pbrs / Prost ns | Ratio | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Small | decode | 43.15 / 81.90 | 1.90× | 42.75 / 81.10 | 1.90× | 6/6 |
| Small | encode | 14.26 / 25.00 | 1.75× | 14.16 / 24.86 | 1.76× | 6/6 |
| Nested | decode | 641.68 / 754.26 | 1.18× | 633.85 / 755.52 | 1.19× | 6/6 |
| Nested | encode | 155.19 / 364.33 | 2.35× | 148.91 / 362.01 | 2.43× | 6/6 |
| Numbers | decode | 358.82 / 3,089.67 | 8.61× | 344.57 / 3,147.25 | 9.13× | 6/6 |
| Numbers | encode | 59.87 / 4,006.69 | 66.92× | 57.30 / 4,031.86 | 70.36× | 6/6 |
| Strings | decode | 3,261.11 / 4,835.49 | 1.48× | 3,199.01 / 4,857.47 | 1.52× | 6/6 |
| Strings | encode | 559.09 / 740.56 | 1.32× | 557.21 / 725.12 | 1.30× | 6/6 |
| Large | decode | 237,684.59 / 279,729.51 | 1.18× | 234,768.76 / 273,215.16 | 1.16× | 6/6 |
| Large | encode | 28,516.15 / 82,743.44 | 2.90× | 28,784.52 / 80,698.20 | 2.80× | 6/6 |

Only the two `Numbers` operations cleared 3× in both orders. Packed
fields can stay in wire form until read. See [first access](../sx-record-counts/README.md)
for that separate cost. `Large` decode takes the most time and has
the smallest lead in the Prost-first run. PK-33h will isolate the
cost of each record. The [full SX comparison](../../gap-audit.md#sx-benchmark-coverage)
still needs the other implementations and both RPC endpoints.

## Did the tail improve?

We compared the new parser with [the previous pbrs parser at `3dfc7e0`](https://github.com/mingley/pure-protobuf/commit/3dfc7e0456eaaac98cc921b0c5cf880d91c28858).
Each session used 12 paired processes per operation, six in each
order. CPU is process time per operation over 401 batches of four
for SX. Wall p50 and p99 come from separate runs of 10,001 individual
operations per process. Each entry compares the old and new process
medians.

| SX parse and drop | CPU ns | Single p50 ns | Single p99 ns |
| --- | ---: | ---: | ---: |
| Slice, first session | 4,553 → 3,232 | 4,262 → 2,959 | 7,917 → 4,882 |
| Slice, second session | 4,523 → 3,199 | 4,211.5 → 2,955 | 7,281 → 4,772.5 |
| Shared, first session | 4,651 → 3,273 | 4,322 → 3,015 | 7,682 → 4,827.5 |
| Shared, second session | 4,551 → 3,255 | 4,266 → 3,024.5 | 7,617 → 4,918 |

[Batch pairs](trial/times.jsonl) · [Second session](again/times.jsonl) ·
[Single operations](trial/single.jsonl) · [Second session](again/single.jsonl)

Median SX CPU fell 28–30%. The new parser had lower single-operation
p99 in 24 of 24 slice pairs and 23 of 24 shared pairs. These are
comparisons with the earlier pbrs runtime. The SX timing protocol
above does not measure single-operation tails against Prost.

The short controls were mixed. For example, on the 1,025-byte ASCII
slice, p99 went from 1,928 to 1,312 ns in the first session and from
1,863 to 2,023 ns in the second. Neither the 1,024-byte nor the
1,025-byte input has enough strings for batched validation.

One [warm write control](screen/README.md#what-changed-for-writes)
got slower. For the 1,024-byte slice, p50 per write increased by about
6% in batches. Shared writes got faster. With both parsers feeding
the same encoder in one executable, p50 changed by at most 0.05%.
The difference between builds remains open. Do not infer a write
speedup from the decode improvement.

## Why the parser changed

PK-33g targets decode CPU on long runs of checked strings. The
hypothesis was that checking a longer byte range would reduce per-field
work without changing what the parser stores.

For checked strings on fields 1 through 15, generated code calls
[one runtime loop](../../../src/lazy.rs) instead of emitting the length
scanner at every call site. The loop looks ahead only across complete
items with the same tag. It reserves the repeated container once and
keeps one mutable borrow while appending. An empty container allocates
space for at least four values. The [allocation-order check](screen/README.md)
explains why the runtime creates the header before the vector buffer.
A lone invalid field still fails before this allocation.

For at least **64 consecutive values**, it can check one UTF-8 range
from the first payload to the final byte. It keeps the intervening tag
and length bytes in that range. Each is ASCII, so an incomplete character
cannot continue in the next field. If the range fails validation, the parser falls back to
individual field checks before appending any value. That preserves
the successful prefix and the error cursor on merge.

- A multibyte length between payloads disables batching. The first length
  sits outside the validated range. Wider tags and unchecked proto2
  strings still take their previous paths.
- An earlier [eight-value prototype](../sx-strings-decode/README.md#next-test)
  showed worse sparse p99. Retaining the old scalar checks for shorter
  runs leaves the 37-value controls outside the batched path.
  The new reservation strategy still applies to them.
- The parser avoids a second pass over long payloads by falling back
  to individual checks when an intervening length uses multiple bytes.
  The [boundary sweep](boundary.jsonl)
  includes empty and mixed fields, 1–128 byte payloads, 1–128 values,
  63/64/65 values at the crossover and both input types.

## Costs and limits

[Callgrind before](../sx-strings-decode/sx-slice-drop-pbrs.svg) ·
[After](trial/sx-slice-drop-trial.svg) · [All 84 operations](trial/costs.jsonl) ·
[Retained bytes](trial/live.jsonl)

| Parse and drop | Old instructions | New instructions | Change |
| --- | ---: | ---: | ---: |
| SX slice | 62,729 | 43,771 | −30.22% |
| SX shared | 63,794 | 44,843 | −29.71% |
| Same lengths, ASCII, slice | 58,331 | 42,388 | −27.33% |
| Same lengths, multibyte endings, slice | 65,431 | 45,516 | −30.44% |
| 1,024-byte slice | 12,709 | 12,559 | −1.18% |
| 1,025-byte slice | 21,372 | 21,221 | −0.71% |

In the SX slice profile, `merge_inner` fell from 52,163 to 33,204
instructions per parse. The old profile charged 15,455 to
`core::str::converts::from_utf8`, 24.64% of the whole operation.
The new profile charged 2,040 to the AVX2 validator, 4.66% of
the operation. Other CPUs can select different validators.

All 84 request counts and byte totals matched. All 14 retention probes
matched too. On SX, 89 requests still leave **9,969 bytes** live after
dropping the caller's buffer, against Prost's **7,391**. Detaching the
first string and dropping the message leaves **49 bytes** in both.
The [sparse clone cost](../sx-strings-decode/README.md#costs-by-operation)
remains open. None of the 160 boundary controls exceeded 1% more
instructions. The largest increase was 0.20% with five strings of
128 bytes on shared input.

Across eight repository controls, the largest instruction increase
was 0.04%. Allocation requests, bytes and copy counters were unchanged.
Revert the parser if the SX slice saving falls below 2%, any control
adds more than 1% instructions, allocation or retention grows, or
a tail regression reproduces under the paired checks.

## Correctness

The [generated SX consumer](../sx-strings-decode/merge.rs) passed 2,070
sequences on both input types. The [bundled FieldMask tests](../../../tests/repeated_storage.rs)
exercise merge into existing data, invalid UTF-8 at every position in
63–65 item runs, a character split across payloads, unknown fields,
truncation, a multibyte first length followed by 63 short values,
nonminimal lengths and tags, wider tags and unchecked
proto2 text. [Direct helper checks](../../../tests/string_arm.rs)
cover invalid offsets, tags and inconsistent backing buffers.

[Google protobuf v35.1](conformance.json) passed 5,631 binary/JSON
and 909 text cases in each required run and the recommended run.
The runner covers through Edition 2023. The stable checks include the
live cross-version stub consumer. Regenerate with matching generator
and runtime versions as described in [the codegen guide](../../codegen-compatibility.md#troubleshoot-a-missing-runtime-helper).

## Replay and reproduce

Run these commands from the repository root with Python 3.10+.

```sh
d=docs/evidence/sx-strings-runs
old=docs/evidence/sx-strings-decode
for order in pbrs prost; do
    python3 -B bench/sx/report.py "$d/$order-first.jsonl"
done
python3 -B "$d/boundary.py"
for session in trial again; do
    python3 -B "$old/measure.py" --trial "$d/$session"
    python3 -B "$old/measure.py" --trial --single "$d/$session"
done
```

### Collect fresh measurements

Use Linux with CPU 0 available, Bash, Git, Rust, Valgrind and `protoc`.
Set `SX_GRPC_DIR` to the [pinned SX tree](../../../bench/sx/README.md#compare-the-rust-codecs).
For the two standard comparisons follow that guide at the new revision
below, alternating `DRIVERS="codec-pbrs codec-prost"` and
`DRIVERS="codec-prost codec-pbrs"` with `REPEAT=3` and separate output
files. This host used [reconstructed SX inputs](../sx-codec/README.md#reproduce-and-interpret).
Check the [hashes](../../../bench/sx/fixtures.sha256) against a direct
checkout before external use.

Use separate target directories for the standard driver and the probes.
A first attempt reused a test binary named `codec-pbrs` and failed
the report parser. Those records were discarded. The [merge check](../sx-strings-decode/merge.sh)
now builds as `sx-strings-merge`. Running it alongside a fresh driver
left the driver's SHA-256 unchanged.

The probes use the [same sampler and ownership rules](../sx-strings-decode/README.md#reproduce)
as PK-33f. The earlier `6b2507e` binary was reused for the base because
only evidence and planning changed at `3dfc7e0`. See the [binary hashes](hashes.txt).
`trial` denotes the new runtime. `pbrs` in the paired results denotes the
base. The following commands rebuild both from Git. Use a checkout with
the full history back through `6b2507e`. The paired sessions share
the same allocation and instruction profiles.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-strings-runs"
old="$PWD/docs/evidence/sx-strings-decode"
work=$(mktemp -d)
base=3dfc7e0456eaaac98cc921b0c5cf880d91c28858
trial=a41a88d0974be131138bcfa569e9000f0ac12b31
export CARGO_TARGET_DIR="$work/target"
bash "$old/prepare.sh" "$work/tools"
for role in base trial; do
    src="$work/src-$role"
    dest="$work/prior"
    if [[ $role == trial ]]; then dest="$work/trial"; fi
    mkdir "$src"
    git archive "${!role}" Cargo.toml Cargo.lock README.md build.rs src \
        bench/sx tests/proof/codec_benchmark/src/main.rs | tar -x -C "$src"
    PBRS_SRC="$src" bash "$work/tools/build.sh" "$dest"
    bash "$old/merge.sh" "$src"
done
python3 -B "$d/boundary.py" profile "$work"
python3 -B "$d/boundary.py" "$work"
# Use equal-length executable paths for both drivers.
sed 's/^            root = root.parent$/            root = root.parent \/ "prior"/' \
    "$old/measure.py" > "$work/paired.py"
python3 -B "$work/paired.py" --trial profile "$work/trial"
python3 -B "$work/tools/flame.py" "$work/trial/sx-slice-drop-trial.cg"
mkdir "$work/again"
cp "$work/trial/"{time,live.jsonl,costs.jsonl} "$work/again/"
for session in trial again; do
    dest="$work/$session"
    taskset -c 0 python3 -B "$work/paired.py" --trial pair "$dest"
    taskset -c 0 python3 -B "$work/paired.py" --trial --single pair "$dest"
    python3 -B "$old/measure.py" --trial "$dest"
    python3 -B "$old/measure.py" --trial --single "$dest"
done
```

The [boundary driver](boundary.py) builds canonical messages for the
generated SX `Strings` type. Each profile covers eight batches of eight
parses for instructions, four batches of eight for allocations and a
separate fresh-message retention check. The decoder has to reproduce
every input before measurement. Measurements ran on an AMD EPYC 9V74
under Linux 6.18.64, Rust 1.100.0 and Valgrind 3.24.0. Shared-host
scheduling can affect wall tails even with CPU affinity.

### Repository checks

At each of the two revisions, run the same eight [dev-loop](../../../scripts/devloop.sh)
cells with a shared results directory. Set `role=base` at `3dfc7e0` and
`role=trial` at `a41a88d`. The [base](base/guard.json) and [trial](trial/guard.json)
files include the counters. Use the dedicated paired runs above for
wall times. The repository check ran alongside compilation.

```sh
cells=codec.pbrs.owned_decode,codec.pbrs.parse_touch
cells+=,codec.pbrs.tags_32_owned_decode,codec.pbrs.tags_32_parse_touch
cells+=,codec.pbrs.small_name80_encode,codec.pbrs.small_name80_decode
cells+=,codec.pbrs.map_8_parse_touch,codec.pbrs.map_64_parse_touch
baseline=()
if [[ $role == trial ]]; then baseline=(--baseline "$work/base.json"); fi
CARGO_TARGET_DIR="$work/devloop" ./scripts/devloop.sh --iters 300 --repeats 3 \
    --cells "$cells" "${baseline[@]}" --out "$work/$role.json"
```

At `a41a88d`, install the Rust `thumbv7em-none-eabi` target and
Rust 1.85.0. The live compatibility test uses an offline Cargo consumer
and needs its dependencies in the local cache.

```sh
unset CARGO_TARGET_DIR
cargo fmt --all -- --check
checks=(--locked -p pbrs --lib --test string_arm --test repeated_storage
    --test runtime --test typed --test fuzz_parse --test depth)
cargo test "${checks[@]}" --test codegen_compat
cargo +1.85.0 test "${checks[@]}"
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked --all-features -p pbrs --lib --test string_arm --test repeated_storage -- -D warnings
cargo test --locked --release --manifest-path bench/sx/Cargo.toml
./scripts/conformance.sh
./scripts/regen-generated.sh --check
```
