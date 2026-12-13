# When does a packed field benefit from grouping?

**PK-18f · local dev-loop evidence · 2026-12-13.** When writing eight
reflected `fixed32` values into an existing vector, the current writer
used 11.57% fewer instructions than the old one. With seven values it
used 1.56% more. The first complete group matters.

If you control the destination, [reuse the output vector](../../guides/codegen.md#read-and-append-a-repeated-extension)
and measure your actual field lengths. For the 42-byte message here, the
current writer made three allocation requests totaling 98 bytes on fresh
output and none on reuse. Nested messages can still allocate on reuse.

## How often did pbrs reach 3×?

Each row covers the same 39 messages. A case passes here only when the
median paired `prost-reflect` / pbrs ratio reaches three in **each** of
three eight-round blocks in **both** release builds. The four timing
measures are process CPU, elapsed time, p50 and p99. The primary peer runs
from the same executable as current pbrs. The last column also requires
the same result against the peer linked with both older revisions.

| Operation | CPU | All four | All four with every peer link |
| --- | ---: | ---: | ---: |
| Fresh vector | 32/39 | 23/39 | 23/39 |
| Reused vector | 32/39 | 32/39 | 31/39 |
| Serialized length | 31/39 | 15/39 | 15/39 |

The [report](report.py) lists every miss. For instance, reusing the vector
for `short` (16 packed IDs) cleared 3× in the main comparison. Its lowest
block p50 ratio fell from 3.07 to 2.94 when running the peer linked with
the old writer in the build without debug info. Long fixed-width fields
missed even on CPU. These results describe reflected writes and sizing.
Generated bindings, the Google kernel and gRPC endpoints require their own
comparisons.

### Reused output in the release build without debug info

Times in ns per operation are medians across the 24 rounds. Ratios are
medians of the paired ratios. Each p50 and p99 pair shows pbrs first.

| Input | pbrs CPU | Peer CPU | Peer / pbrs CPU | p50 | p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 7 words | 30.18 | 148.03 | 4.85× | 50 / 155.5 | 51 / 191 |
| 8 words | 28.23 | 146.23 | 5.18× | 40 / 155.5 | 51 / 195.5 |
| 256 words | 265.76 | 415.05 | 1.56× | 271 / 421 | 281 / 470 |
| 256 doubles | 266.61 | 428.74 | 1.60× | 275.5 / 430.5 | 281 / 480 |
| Several fields | 100.79 | 714.98 | 7.11× | 110 / 711 | 120 / 801 |

## Why the small mixed message matters

[PK-18e](../reflection-sinks/README.md#what-got-slower) found a CPU loss
on `several/reuse`. The exact fixture has three IDs, two words, one double,
two booleans and a label. Neither fixed-width list fills a group. The
[original change](https://github.com/mingley/pure-protobuf/compare/3464bb2b7a797b526e9598e5a769aca51a2ef556...5a5ccbecf0d93ff9681fe27def02e65bdf547c62)
also added a shortcut for sizing a single fixed-width value.

[Two diagnostic builds](factor.py) vary those changes independently.
The table partitions the [Callgrind profiles](stages.json) into exclusive
instruction counts per reused write, rounded to the nearest instruction.
The first column counts everything under `compute_size`. The second counts
the packed writer callbacks and their callees. The remainder includes
inlined sizing in the write path, headers, descriptor lookups, other fields
and the loop. The last two columns compare the old CPU time with each
writer's CPU time. Below one means the old writer took less CPU.

| Writer | Size preflight | Packed emission | Remainder | Total | Old / writer, debug 1 | Old / writer, debug 0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Old, `3464bb2`](old.svg) | 729 | 231 | 954 | 1,914 | 1 | 1 |
| Size shortcut only | 718 | 231 | 940 | 1,889 | 0.975 | 0.954 |
| Grouped emission only | 729 | 239 | 954 | 1,922 | 0.974 | 1.050 |
| [Both, `5a5ccbe`](grouped.svg) | 718 | 239 | 940 | 1,897 | 0.939 | 0.954 |
| [Current, `ddafbf0`](current.svg) | 718 | 239 | 940 | 1,897 | 0.965 | 1.012 |

- The size shortcut saved 25 instructions and grouped emission added
  eight. The net saving was 17. In a separate [diagnostic build](separate.sh)
  that prevented inlining `packed_payload`, its calls **during writing**
  fell from 156 to 147 instructions. Preflight fell from 758 to 749.
  Preventing inlining changes code generation. Those counts belong to
  that build alone.
- The earlier CPU loss reproduced on `5a5ccbe`. It also appeared when
  measuring length alone (old / grouped 0.928 and 0.969), which never
  calls the writer. The emission-only build even changed that length-only
  CPU ratio to 0.925 and 1.037 with unchanged length instructions.
  On `ddafbf0` the direction of the reuse result varied across builds.
  All 117 instruction and allocation rows matched `5a5ccbe` exactly.
  Code placement and scheduling remain possible causes. The timing
  evidence does not isolate either. **No runtime change.**
- Pairing two words with **two** doubles removed the single-value
  shortcut. That case took 1.03% more instructions on reuse and 1.07%
  more for length than the old writer. Seven words alone took 1.18%
  more on fresh output and 1.56% more on reuse. These four rows exceeded
  the 1% regression limit on the extended set. All 28 earlier vector
  costs reproduced exactly for old, grouped and peer.
- The 16th double crosses 127 payload bytes. Its prefix grows by one byte
  just as the second group becomes complete. The 16th word also completes
  a group but keeps a one-byte prefix. Both benefited on reuse, with
  18.02% and 18.23% fewer instructions respectively.

## What to try next

**PK-18g.** For the 13-byte `nested` fixture, [pbrs](current.json) made
two allocation requests totaling 24 bytes even on reuse. The [peer](peer.json)
made none. Inspect `write_scalars` in [the reflected writer](../../../src/dynamic.rs).
It creates an inner vector to learn the child length. Compare direct
child output with that baseline. Check the cost of extra size walks on
deep trees, empty children, groups, unknown fields and two-slice outputs.

Keep the seven-word and two-plus-two cases on the short-field watch list.
Retest CPU across independent links before changing a cutoff. Include
mismatched values since a width multiplied by a count can overstate the
actual payload.

## Check the data or run it again

From the repository root, read the saved results without compiling anything.
The CSV has one row for each build, operation and implementation. Times are
medians. Ratios use the median of the within-round ratios.

```sh
study=docs/evidence/reflection-short
python3 -B "$study/report.py"
python3 -B "$study/report.py" --csv > /tmp/reflect-short.csv
```

For a new local run use Linux x86-64, Rust 1.100.0, Python 3.12, GNU sed,
`protoc` 35.1, Valgrind 3.24.0 and a populated Cargo cache. Fetch all three
revisions before going offline. Choose one available CPU for timing. Only
the two optional Python reader checks need `protobuf==7.35.1`.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-short"
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$study/build.sh" "$out"
cd "$out"
bash "$study/factors.sh"
taskset -c 2 python3 -B "$study/profile.py" grouped old current peer size emit
taskset -c 2 python3 -B "$study/timing.py"
bash "$study/separate.sh"
bash "$study/flames.sh"
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION="$backend" python3 -B "$study/check_inputs.py"
done
python3 -B "$study/report.py" "$out"
```

### What is measured

- [The harness](inputs.py) extends the [PK-18e vector consumer](../reflection-packed-20261213/probe.rs)
  with short messages and a separate length measurement. The [schema](../reflection-packed-20261213/cases.proto)
  and all 14 original messages stay fixed. The new cases cover one and
  7–9 and 15–17 words, doubles or both with other fields. Four controls
  vary only the two fixed-width lists. Rust checks the parsed lengths
  and output bytes of both implementations against C++ `protoc` before
  measuring. The reused buffer is checked again afterwards.
- Each operation starts from a parsed `DynamicMessage`. Fresh output uses
  `serialize` and `encode_to_vec`, including destruction of the result.
  Reuse clears an exactly preallocated vector and calls `encode`. Length
  compares `serialized_len` with `encoded_len`. Descriptors, parsing and
  verification are outside all measurements.
- [The samples](samples.json.gz) record wire bytes, iterations, process
  CPU ns, elapsed ns, p50 ns and p99 ns. Each timing batch follows 32
  warmups. The separate 4,096 single-operation timings include clock
  overhead. Close percentile results on these short operations can move
  by an entire clock tick.
- [The order](timing.py) balances all eight processes across positions
  and immediate neighbors in each eight-round block. Three blocks per
  build give 24 paired rounds. Adjacent rounds reverse process order and
  which build runs first. CPU affinity limits migration on this shared
  host. It does not reserve a physical core.
- [Instruction and allocation counts](profile.py) come from the build
  with release debug info level 1. Those columns in the CSV are blank for
  debug 0 and both peer link controls. Each cost row records bytes on the wire,
  Callgrind instructions over 256 operations, allocation requests per
  operation and bytes requested per operation. The separate [allocation
  check](../reflection-person-20261207/pool-reuse/meter.rs) counts
  reallocations and checks that requested and released bytes balance
  across 64 operations. See [old](old.json), [grouped](grouped.json),
  [current](current.json), [size only](size.json), [emission only](emit.json)
  and [peer](peer.json).

## Compatibility checks

[Current source](https://github.com/mingley/pure-protobuf/commit/ddafbf05939a39c8a11a6ec62e10a7c5af3af55b)
was clean for the runtime checks. C++ `protoc` supplied the inputs. Both
Google Python backends re-encoded all 39 byte for byte. Rust 1.100 passed
310 focused tests. Rust 1.85 and 1.100 each passed 210 reflection-only
tests. The [segmented tests](../../../tests/dynamic.rs) cover all six
fixed-width variants, a wrong variant, signed zero, NaN payloads and
unknown fields. In a scratch copy of the group test, 15 matching values
and a mismatch before value 0, 8 or 16 in a 17-value list also passed
at every split. The size preflight in `encode` is unchanged.

[Google conformance](conformance.json) through Edition 2023 passed twice
with required checks and once with recommended checks. Each run had 5,631
binary/JSON and 909 text successes, with no skips or failures. Strict
Clippy passed. Offline Cargo Deny passed with six unmatched policy warnings.

Run from the repository root with the pinned conformance prerequisites.

```bash
export CARGO_NET_OFFLINE=true
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge --test depth --test conformance_json_output --test differential_binary
for toolchain in 1.85.0 1.100.0; do
    cargo "+$toolchain" test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
done
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo deny --offline --locked check
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
cargo fmt --all -- --check
python3 -B scripts/plan-lint.py
```
