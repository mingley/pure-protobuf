# Parsing an empty packed field

**An empty packed run leaves earlier values alone.** For example, an
empty batch between 7 and 9 still produces `[7, 9]`. [Regenerate your
bindings](../../benchmarks.md#parse-a-field-sent-in-several-runs) to
skip allocating space for a batch that adds no values.

**PK-04al · dev-loop results for generated Rust bindings.** At
`23d33a7c95a9f4af3b5594c563d9def2e3cdc00c`, reading one empty packed
int32 run in `Rpc32` took no allocations. The base needed one 224-byte
allocation. The new parser ran **2.15–2.18×** as fast as Prost in
that case. **13 of 37 cases trailed Prost**, down from 21. The
same **three cases** reached 3× in both builds. One of those three
defers the first read.

These measurements cover two message shapes on one host. RPC
performance, reflection and the Google-generated kernel need
separate measurements.

## Why the parser allocated

The [original probe](../packed-sparse-storage-20261214/README.md#next-experiment)
reproduced on `05b96f55935335c1f71618b720117bdc0c48fbeb`. For
`TestAllTypesProto3` the three bytes `da 04 00` requested 592 bytes
in both `parse` and `parse_bytes`. An empty input and empty runs
for two inline fields requested none. The regression test failed on
the base with one allocation per API.

The [generator](../../../src/codegen/parse.rs) used to acquire a
mutable reference to the field before the [runtime](../../../src/packed.rs)
could discover an empty payload. For a field stored off the parent
that reference can allocate the whole group. A nonfinal varint run
can also cause a copy of the input to back a lazy field.

The hypothesis was that checking for an empty span first would remove
both requests and cut work on reads without changing merge order or
clone behavior (A13, A8, F1). The generated parser still reads and
bounds-checks the length. It skips the mutable lookup only for empty
runs in the separate group. Varint inputs over `u32::MAX` still take
the runtime path for offset checks. We inspected that branch without
constructing a multi-gigabyte input. Inline fields, public signatures
and the runtime stay unchanged. Derived debug output may now show
`None` for the group and a caller's optional wire buffer may stay empty.

## Results

Each timing entry shows the median paired CPU ratio on logical CPUs
4 and 2 in that order. Above 1 favors the new parser. The [replay](#replay)
also reports elapsed time, p50/p99, instructions and requests per peer.

| Case | Requests, old → new | Requested bytes | Callgrind instructions | Old / new | Prost / new |
| --- | --- | --- | --- | --- | --- |
| `empty1` | 1 → 0 | 224 → 0 | 491 → 194 | 2.67 / 2.73 | 2.15 / 2.18 |
| `empty8` | 2 → 0 | 256 → 0 | 2143 → 824 | 3.12 / 3.11 | 1.02 / 1.01 |
| `shareempty1` | 1 → 0 | 224 → 0 | 617 → 282 | 2.02 / 1.96 | 1.46 / 1.43 |
| `fixedempty1` | 1 → 0 | 224 → 0 | 452 → 190 | 2.78 / 2.64 | 2.27 / 2.16 |
| `fixedempty8` | 1 → 0 | 224 → 0 | 1327 → 792 | 1.90 / 1.89 | 0.98 / 0.99 |
| `scalarempty1` | 2 → 0 | 248 → 0 | 766 → 227 | 3.00 / 2.98 | 1.95 / 1.93 |
| `mixed16` | 6 → 6 | 504 → 504 | 5132 → 4702 | 1.06 / 1.05 | 0.61 / 0.60 |
| `read1` | 4 → 4 | 368 → 368 | 1213 → 1217 | 1.00 / 0.99 | 0.60 / 0.59 |
| `fullsend1` | 8 → 8 | 1295 → 1295 | 4856 → 4743 | 0.98 / 0.97 | 1.17 / 1.15 |

For `empty1`, the [base profile](base-profile.json) and [flamegraph](base-1000.svg)
show 250 instructions in `__pbrs_merge_heavy` (51%), including 88
in `calloc`. [After](trial-profile.json), the [same profile](trial-1000.svg)
shows 65 (34%) with no `calloc`. Dropping the message fell from
121 to 12. The named bulk counters in the JSON track specialized
operations that do not run on this input.

The [development work limits](../../plan/world-class/README.md#scoreboard)
hold here. The eight empty-read cases saved 40–70% of simulated
instructions. None of the 37 cases requested more allocations or bytes.
A nonempty varint run cost four extra instructions. The largest increase
was 0.55% on `sharesplit256`. Repeat the comparison before extending
the change. Revert if empty reads lose the 2% saving in both work metrics,
any control regresses over 1% in work or a correctness check fails.

| p50/p99 in ns, CPU 4 then CPU 2 | Old | New | Prost in new build |
| --- | --- | --- | --- |
| Timer | 20/31 · 20/31 | 20/31 · 20/31 | Same timer |
| `empty1` | 50/71 · 50/70 | 40/41 · 40/41 | 50/71 · 50/61 |
| `empty8` | 131/160 · 131/160 | 60/90 · 60/100 | 60/70 · 60/70 |
| `fullsend1` | 351/401 · 351/531 | 351/510 · 350/511 | 381/451 · 390/641 |

These individual samples include substantial timer cost. The CPU
ratios above use batches. We saw no cgroup throttling. Even the
unchanged Prost timing moved by over 2% between linked builds in
11 cases on CPU 4 and 10 on CPU 2.

## Losses and slower controls

`read0`, `read256` and `parse256` reached 3×. The last omits the first
read and lets pbrs defer work. Only `read256` includes a populated list
and a full sum. The following still trailed Prost.

- One ID in `read1`, `shareread1`, `fixedread1`, `lead1`, `clone1`,
  `cycle1`, `edit1` and `forward1`. Just reading the ID on a slice
  took four requests and 368 bytes against Prost's one and 16 bytes.
- Eight empty fixed-width runs in `fixedempty8` and mixed runs in
  `mixed16`, `fullmixed16`, `sharemixed16` and `fixedmixed16`.

**The populated forwarding case carries a timing cost.** The initial
capture showed over 1% slower time on both CPUs for `fullsend1`,
`clone1`, `fullforward16` and `fulledit16`. Longer checks with two
consumers found the following.

- In the smaller program `fullsend1` took **3.2% and 2.8% more CPU**
  despite the reduction in simulated instructions. In the joint program
  old/new CPU ratios were 0.979 and 1.004. Both programs ran
  `empty1` at least 2.69× as fast as their respective base.
- The other three flags repeated in the longer joint checks. None
  exceeded a 1% slowdown on both CPUs in the smaller program. That
  program did see 1.2% and 1.6% more CPU on `split256`. Keep these
  controls in the next comparison. The measurements establish no cause
  for the difference between executables.

## Why skip the lookup even when storage exists?

A [second version](existing/guard.patch.gz) skipped the append only
when the field group was still absent. Its own paired comparison
reached 3× on 3/37 and trailed Prost on 15/37. It increased simulated
instructions by 1.73%, 1.04% and 1.77% for `mixed16`, `fullmixed16` and
`sharemixed16`, exceeding the work limit. It also left the slower
`fullsend1` timing in both consumers.

This difference matters for memory too. In the [sibling probe](sibling.rs)
we set `packed_sfixed32` to `[1]`, then merged an empty `packed_int32`
before one or many scalar values using `merge_bytes`. For a 5-byte
merge that version requested 24 bytes. For 65,535 bytes it requested
65,552. The selected parser requested **zero** on both. Both versions
requested zero when the sibling was absent. With the sibling encoded
at the start of the input, `parse` requested 752 and 66,280 bytes in
the alternative and 720 bytes in both cases with the selected parser.

The [earlier runtime experiments](../packed-empty-20261213/README.md)
affected inline lists too. This change leaves those parsers alone.

## How to read the cases

The [consumer](consumer.rs) uses two generated versions of
[Rpc](../../../proto/codec_cases.proto). Field 6 is a packed `int32`
list in `Rpc32` and a packed `sfixed32` list in `RpcFixed`. Both group
the list with other fields in a separate allocation.

- `empty1` and `empty8` parse one or eight empty runs, sum all IDs
  and drop the message. `send` parses and reserializes. These suffixes
  count empty runs. All other suffixes count IDs.
- `read` parses and sums all IDs. `read0` omits the field. `parse`
  skips the read. `lead` prepends an empty run. `split` sends eight
  equal batches. `mixed` also inserts an empty run between batches.
  IDs cycle through 1 to 127.
- `forward` parses and writes. `edit` also appends 99. `clone` copies
  and drops an unread message parsed before timing. `cycle` parses,
  reads, clones, drops the source, reads the copy and drops it. Each
  write uses a fresh vector.
- `fixed` selects `RpcFixed`. `scalar` adds `id = 7`. `full` sets all
  eight siblings including one child and one map entry. Empty runs in
  `fullsend1` and `scalarempty1` precede the siblings. `share` clones
  already shared `Bytes` for each decoder. Other cases borrow slices.

Both peers parse and validate the same bytes. Before timing the
consumer checks summed IDs, canonical output, editing and cloning
against Prost. pbrs can keep the first run encoded until a getter
needs it. `parse256` measures that contract
separately from `read256`, which includes materializing and summing all
256 IDs. These inputs do not exercise unknown-field preservation.

[Capture](compare_runs.py) uses 16 shuffled paired blocks per logical
CPU on one host. CPU 2 uses four times the CPU 4 batch sizes. Build
and peer order alternate. Meeting 3× requires median paired speed ratios
of at least 3 for both CPU and elapsed time against the faster linked
Prost in each pair, on both CPUs. A loss means at least one metric
trailed on each CPU. Individual p50/p99 use 8,192 separate samples
including timer cost. A separate executable counts allocation and
reallocation requests at their full size in two batches of 2,000.
Callgrind subtracts the total for 500 iterations from 1,000 and divides
by 500.

[Longer checks](controls.py) alternate builds in 24 pairs per CPU at
six times the original batch sizes. They compare pbrs with its own base
in the joint executable and [a consumer](single.sh) timing just pbrs
`Rpc32`. Both use Prost for fixture setup and validation.

## Replay

Start in the checkout root. For a quick read, the last eight lines
of `compare_runs.py` list every case that reached 3× or lost on both
CPUs. The full report gives the measurements behind each verdict.

```sh
study="$PWD/docs/evidence/packed-empty-wire-20261214"
python3 -B "$study/compare_runs.py"
python3 -B "$study/controls.py"
python3 -B "$study/compare_runs.py" --results "$study/existing"
python3 -B "$study/controls.py" --results "$study/existing"
```

Rebuild with the pinned Git history. We used Linux x86-64 on AMD EPYC
9V74, Rust 1.100.0, ThinLTO with one codegen unit, Prost and prost-build
0.14.4, protoc 35.1, Valgrind 3.24 and Python 3.12. Replace 2 with a
second allowed logical CPU other than the highest allowed CPU.

```sh
(
    set -eu
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/single.sh" base
    bash "$study/build.sh" trial
    bash "$study/single.sh" trial
    (cd samples && python3 -B "$study/compare_runs.py" --capture 2)
    python3 -B "$study/controls.py" --capture
)
```

For the alternative repeat from a fresh directory with `build.sh existing`
in place of `build.sh trial`. Use `single.sh trial` for both versions.

## Compatibility

[Storage tests](../../../tests/repeated_storage.rs) cover both public
input APIs, empty runs, non-minimal zero lengths, cached output,
a mix of empty and populated runs, following fields, a reusable
shared input and malformed lengths and payloads. [protoc 35.1 and
Python upb 7.35.1](peers.py) agreed on eight canonical outputs and four
rejections. Python upb also preserved existing values during merge.

```sh
cargo test --locked -p pbrs --test repeated_storage empty_packed_runs
python3 -B "$study/peers.py"
```

Repeat the [owner check](owners.rs) and [sibling check](sibling.rs)
in a scratch checkout. Empty runs alone held no frame after parsing.
A following one-byte ID kept the 1,024-byte shared frame alive through
a clone, then released it on mutation. The 1,025-byte and 65,536-byte
frames were already released after parsing.

```sh
(
    set -eu
    test ! -e tests/empty_run_owners.rs
    test ! -e tests/sibling_probe.rs
    cp "$study/owners.rs" tests/empty_run_owners.rs
    trap 'rm -f tests/empty_run_owners.rs tests/sibling_probe.rs' EXIT
    cat tests/repeated_storage.rs "$study/sibling.rs" > tests/sibling_probe.rs
    cargo test --locked -p pbrs --test empty_run_owners
    cargo test --locked -p pbrs --test sibling_probe -- --exact --nocapture \
        empty_run_with_a_populated_sibling one_value_before_a_large_fixed_run
)
```

### Local checks

From a checkout with the [pinned tools](../../../scripts/regen-generated.sh)
and cached dependencies, run these checks. The Rust 1.85 tests use
the minimum supported compiler. The other Cargo checks used 1.100.0.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
RUSTDOCFLAGS="-D warnings" cargo doc -p pbrs --locked --no-deps
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test plugin --test pbrs_build
cargo test --locked -p pbrs --test onboarding adapter_descriptor_sets_match_pinned_protoc_and_generated_output -- --exact --ignored
# With protoc 36.1 on PATH
cargo test --locked -p pbrs --test plugin edition2024_ -- --ignored
cargo test --locked -p pbrs --test documentation
```

All 13 bundled files matched the generator. The [Google v35.1
runner](conformance.json) passed 5,631 binary and JSON cases and
909 text cases in each of three runs through Edition 2023. The
[Rust compatibility check](../../../scripts/test-rust-out-shared.sh)
passed 248 tests across 19 upstream suites and a local suite, with
seven documented exclusions.

Stable passed 379 focused tests. Rust 1.85 passed 330. The 17 storage
tests without default features, alloc-only thumb build, rustdoc with
warnings denied, formatting, Clippy and offline cargo-deny all passed.
All 13 codegen compatibility tests passed, including the fresh offline
cross-version gRPC consumer.
The build and plugin suites passed 97 tests. The pinned descriptor
comparison passed with protoc 35.1. Both additional Edition 2024 source
tests passed with protoc 36.1. Full Edition 2024 conformance stays open.

The six changed bundled files grew by 11,952 source bytes (0.22%).
The timing executables each gained 16 bytes of `.text` on this build,
from 457,709 bytes for the joint program and 368,013 for the smaller
program. Check with `size -A -d samples/*.time single/*.time` after
rebuilding. These figures cover the two consumers only.

## Next experiment

**One nonempty ID before a large batch can double requested bytes.**
Run the [sibling check](#compatibility) at the source commit. The
second test sends an empty `packed_int32` run, with or without a second
run holding 7, and a 64 KiB `packed_sfixed32` payload. Only the order
of the two fields changes. Both getters and canonical bytes matched
for all eight combinations. Counts cover parsing alone.

| Input to `TestAllTypesProto3` | IDs first, slice | Fixed first, slice | Either order, shared `Bytes` |
| --- | --- | --- | --- |
| Empty only | 3 requests, 66,248 bytes | 3 requests, 66,248 bytes | 3 requests, 66,248 bytes |
| Empty then 7 | 5 requests, 131,920 bytes | 5 requests, 66,376 bytes | 5 requests, 66,376 bytes |

A first nonempty varint run before another field can still ask
[`Wire::ensure`](../../../src/lazy.rs) for a copy of the whole slice.
The [fixed-width parser](../../../src/packed.rs) then makes a separate
copy of its own payload. Test whether a small, sparse first run can
use its own payload without copying the parent. Compare an input where
the next field also benefits from sharing the parent. Include malformed
varints, split runs, clone, edit and full forwarding. Recheck
[shared owner lifetimes](owners.rs) and [the slower controls](#losses-and-slower-controls).
