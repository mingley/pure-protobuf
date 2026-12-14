# One ID or two before a large batch

An ID of 300 takes two bytes. So do the IDs 7 and 0 together. Both
used to make the borrowed slice parser copy the entire input before
it even reached the readings. Now the field keeps those two bytes
and their exact length. [Try both encodings](../../benchmarks.md#parse-a-small-id-before-a-large-batch)
or [replay the measurements](#replay).

**PK-04an · dev-loop · generated Rust bindings.** Compare
`a554a82f721734ed6524dbc866c05289af5f71bd` against
`b8b3bbdbf15058640ccf831928f247ad5825691f`.
Reading ID 300 and all 16,384 samples in a generated `Batch` ran
**1.25× as fast as base** and **3.91–3.97× as fast as Prost** by CPU.
With 32 samples, that same read went from 0.90× to 1.12× Prost.

**31 of 53 cases** reached 3× on both clocks and CPUs, the same
count as before. **Six still trailed** Prost, down from seven.
This matrix emphasizes short prefixes and includes operations
that defer decoding. It measures one host. It gives no direct C,
C++, reflection or gRPC speed comparisons.

## Where the bytes go

The [probe](requests.rs) uses `TestAllTypesProto3` and 64 KiB of packed
`sfixed32`. Each cell shows allocator requests / requested bytes during
parsing. The append row measures only `PackedI64::append_bytes`.

| Borrowed input | Base | New |
| --- | ---: | ---: |
| ID 300 or IDs 7 and 0 first | 5 / 131,920 | 4 / 66,352 |
| Same IDs last | 5 / 66,376 | 4 / 66,352 |
| Overlong 1 first (`81 00`) | 5 / 131,920 | 4 / 66,352 |
| ID 7 first | 4 / 66,352 | 4 / 66,352 |
| Three IDs first (`07 08 09`) | 5 / 131,920 | 5 / 131,920 |
| Empty run and readings only | 3 / 66,248 | 3 / 66,248 |
| Append one or two payload bytes | 2 / 128 | 1 / 104 |

The [runtime](../../../src/packed.rs) reuses `append_bytes` for short
borrowed varint runs when no parent wire exists. Validation still
runs before storage. An empty run can return without creating a
backing wire. Some generated parsers already skip it. For one or
two bytes the private `PackedRun` stores the payload and length
together in the existing 104-byte box. This also saves an allocation
for a short final run. The field still takes eight bytes in this
build. Shared input and merges keep their existing paths. We inspected
the offset check above `u32::MAX` without allocating a 4 GiB fixture.
No new unsafe code, API or dependencies.

The four-field `Batch` has lower fixed costs. With ID 300 first,
the [base profile](base-1000.svg) shows two `Wire::from_slice` calls
at 65,716 simulated instructions each per parse. The [new profile](trial-1000.svg)
shows one. Total instructions fell from [132,746](base-profile.json)
to [66,682](trial-profile.json). In reverse order the parser saved
only 24 requested bytes. With shared input it stayed at 65,784 bytes.
A `bytes` sibling can still need the whole input, at 65,664 requested
bytes on both revisions.

## Generated results

Each row shows base → new for pbrs. The two ratios in each of the
last columns are the median paired CPU ratios on CPUs 4 / 2. A
ratio above 1 favors the updated runtime.

| Case | Requests | Bytes | Simulated instructions | Base / new | Prost / new |
| --- | ---: | ---: | ---: | ---: | ---: |
| `batchwideread65536` | 6 → 5 | 196872 → 131312 | 238218 → 172120 | 1.25 / 1.25 | 3.97 / 3.91 |
| `batchpairread65536` | 6 → 5 | 196872 → 131312 | 238231 → 172133 | 1.24 / 1.22 | 3.96 / 3.97 |
| `batchwidesplitread65536` | 6 → 5 | 196880 → 131312 | 238469 → 172289 | 1.25 / 1.27 | 3.99 / 4.01 |
| `batchwidecycle65536` | 10 → 9 | 262620 → 197060 | 343818 → 277764 | 1.14 / 1.13 | 3.00 / 3.02 |
| `batchwideread4096` | 6 → 5 | 12552 → 8432 | 6180 → 5284 | 1.15 / 1.18 | 3.71 / 3.75 |
| `batchwideread128` | 6 → 5 | 648 → 496 | 2075 → 1756 | 1.24 / 1.24 | 1.12 / 1.12 |
| `batchwideparse65536` | 4 → 3 | 131320 → 65760 | 132746 → 66682 | 2.03 / 1.98 | 15.05 / 14.71 |
| `batchwideemptyparse65536` | 4 → 3 | 131328 → 65760 | 132916 → 66806 | 2.00 / 1.95 | 14.62 / 14.48 |
| `batchwideforward65536` | 7 → 6 | 196888 → 131328 | 199771 → 133699 | 1.57 / 1.48 | 11.58 / 11.18 |
| `batchwideedit65536` | 7 → 6 | 196889 → 131329 | 199732 → 133698 | 1.52 / 1.49 | 11.96 / 11.88 |
| `batchwidebodyread65536` | 3 → 3 | 65680 → 65680 | 222833 → 222733 | 0.99 / 1.00 | 1.12 / 1.12 |
| `mixed16` | 6 → 5 | 504 → 440 | 4715 → 4403 | 1.13 / 1.12 | 0.75 / 0.74 |
| `read1` | 4 → 3 | 368 → 344 | 1222 → 1034 | 1.13 / 1.12 | 0.69 / 0.68 |

Individual elapsed times in ns include clock overhead. Values are
p50 / p99. Prost in this table is linked with the new code.

| Case | CPU | Base | New | Prost |
| --- | ---: | ---: | ---: | ---: |
| `batchwideread65536` | 4 | 6359 / 24347 | 5198 / 23175 | 21212 / 55533 |
| `batchwideread65536` | 2 | 6350 / 11217 | 5168 / 7391 | 21092 / 43195 |
| `batchpairread65536` | 4 | 6360 / 23826 | 5197 / 7882 | 21192 / 43315 |
| `batchpairread65536` | 2 | 6360 / 10085 | 5198 / 7842 | 21152 / 66149 |
| `batchwidecycle65536` | 4 | 10275 / 31347 | 9094 / 29625 | 24006 / 60102 |
| `batchwidecycle65536` | 2 | 10275 / 31697 | 9114 / 23646 | 23996 / 71978 |
| `batchwideread128` | 4 | 161 / 191 | 140 / 220 | 151 / 250 |
| `batchwideread128` | 2 | 160 / 191 | 140 / 181 | 151 / 210 |
| `batchedit65536` | 4 | 2424 / 3335 | 2434 / 2644 | 28163 / 54422 |
| `batchedit65536` | 2 | 2414 / 2664 | 2434 / 3565 | 28252 / 80511 |
| `batchclone65536` | 4 | 70 / 71 | 70 / 71 | 1211 / 1402 |
| `batchclone65536` | 2 | 70 / 91 | 70 / 71 | 1212 / 1312 |
| `fullforward16` | 4 | 460 / 871 | 461 / 651 | 551 / 1302 |
| `fullforward16` | 2 | 451 / 581 | 461 / 570 | 561 / 1302 |
| `mixed16` | 4 | 271 / 961 | 250 / 922 | 190 / 862 |
| `mixed16` | 2 | 271 / 922 | 250 / 921 | 190 / 871 |
| `read1` | 4 | 90 / 161 | 80 / 120 | 70 / 100 |
| `read1` | 2 | 90 / 121 | 80 / 121 | 61 / 80 |

## Gains and losses

- The ID 300 cycle just crossed 3× on paired CPU medians, at
  3.005× and 3.016×. The individual cycle p50 still missed 3×.
  The ID 7 cycle slipped below on CPU 4 at 2.975× even though its
  ratio to base stayed within 0.1% on both CPUs. The two-ID cycle
  also missed, at 2.972× and 3.028×. Linked Prost timings moved by
  over 2% in ten cases on CPU 4 and three on CPU 2. Treat small
  differences near the threshold cautiously.
- Tail times varied across CPUs. The 128-byte full read improved on
  median elapsed time but its p99 rose from 191 to 220 ns on CPU 4.
  For the ID 7 edit, p99 fell on CPU 4 and rose on CPU 2.
- The six losses are `read1`, `read4`, `shareread1`, `mixed16`,
  `sharemixed16` and `fullmixed16`. A single borrowed ID still
  requested 344 bytes in three allocations against Prost's 16 in one.
  For the large full read with ID 300, Prost requested 131,072 bytes
  in 14 allocations.
- In [longer checks](recheck.py) the ID 300 full read ran 1.23–1.25×
  as fast as base. Cloning the unread ID 7 batch (`batchclone65536`)
  took 2.2–2.4% more CPU. Forwarding a populated `Rpc32`
  (`fullforward16`) took 1.2–1.9% more CPU. A separate write check
  put that cost at 1.8–2.0%. Editing the ID 7 batch took 1.7–2.1%
  more CPU in the initial measurements but was within 1% on both CPUs
  in the extra write check.
- The [codec work rule](../../../bench/devloop/src/main.rs) treats
  timing separately. Comparing [base](base-work.json) and
  [new](trial-work.json), instructions fell 27.75% for the large
  ID 300 full read. No pbrs case increased simulated instructions,
  allocation requests or requested bytes by more than 1%. The largest
  increase was 0.79% in `batchparse128` instructions. No syscall,
  lock or retained-heap measurements. No CPU throttling was recorded.

## What the earlier layouts cost

We retained the same fixtures, compiler settings and comparator for
all six alternatives. Each reduced allocation for the two-byte cases
and passed the exhaustive input check. All exceeded the 1% simulated
work limit, so we stopped before the timing sweep.

| Storage | Clone one unread ID plus samples | Parse one ID before 128 bytes |
| --- | ---: | ---: |
| Base | 469 | 891 |
| [Separate one- and two-byte variants](separate/variant.patch.gz) | 487 (+3.84%) | 903 (+1.35%) |
| [Two bytes and an 8-bit length](compact/variant.patch.gz) | 475 (+1.28%) | 902 (+1.23%) |
| [16-bit length and separate guards](guard/variant.patch.gz) | 470 (+0.21%) | 901 (+1.12%) |
| [Combined conditions](combined/variant.patch.gz) | 470 (+0.21%) | 896 (+0.56%) |
| [Separate check for later fields](split/variant.patch.gz) | 470 (+0.21%) | 893 (+0.22%) |
| [Nested short payload branch](nested/variant.patch.gz) | 470 (+0.21%) | 901 (+1.12%) |

Counts are simulated instructions per operation. In the compact build,
`objdump -d -C samples/trial.time` shows separate loads and stores for the
payload and length in `PackedInner::clone_boxed`. The generated clone
also needed to split the first word of an ordinary window.

Grouping the two conditions reduced work on both of these controls.
It also repeated the check for an existing field during merges.
`split256` rose from 5,987 to 6,061 instructions (+1.24%) and
`sharemixed16` from 4,614 to 4,671 (+1.24%).
Separating the check for later fields also missed the limit. The
three affected cases were `split256` (+1.62%), `sharemixed16` (+1.76%)
and `sharesplit256` (+1.39%).

## Inputs and comparisons

The [builder](build.sh) reuses the [generated Batch and Rpc32
consumers](../packed-sparse-input-20261214/README.md#what-the-cases-do)
on both revisions. It keeps all 35 previous cases and adds 18.
A `Batch` suffix counts the sibling's payload bytes. The default
sibling is packed `sfixed32` counting up from zero.

| Name in the report | Change to the input |
| --- | --- |
| `wide` | ID 300 encoded as `ac 02` |
| `pair` | IDs 7 and 9 in one two-byte run |
| `triple` | IDs 7, 8 and 9 in one three-byte run |
| `empty` | An empty run before the IDs |
| `split` | Another run with ID 9 after the readings |
| `body` | A `bytes` field filled with threes instead of readings |
| `reverse` | Sibling first |
| `share` | Both decoders receive a clone of an already shared `Bytes` |

All other inputs use borrowed slices. Both peers validate the same
bytes and produce an owned message. Outside timing the consumer checks
sums, canonical bytes, clone independence and output after appending 99.
`read` parses, sums and drops. `cycle` also clones the read message,
drops the source and reads the copy. `parse` drops without reading.
`clone` copies a pre-parsed unread message. `forward` and `edit`
parse and write to a fresh vector. `edit` first appends 99. Unread
packed data can remain encoded in pbrs. Keep parse-only and clone
figures separate from the cost to materialize all values.

[Measurements](prefix.py) used 16 shuffled pairs per logical CPU on
one Linux x86-64 AMD EPYC 9V74 host. Build and peer order alternate.
Cases run 32 warmups. CPU 2 uses four times the CPU 4 batch lengths.
The summary uses median paired speed ratios to the faster
linked Prost in each block for each clock. A case reaches 3× only if
both process CPU and elapsed time do on both CPUs. A loss means at
least one clock trails on each CPU. [Longer checks](recheck.py)
alternate 24 base and new pbrs pairs per CPU at six times the initial
batch lengths. Timings and allocation counts use separate executables.

The timing binaries also record 2,048 individual elapsed samples per
case, peer, build and CPU. Nearest-rank p50 and p99 include clock cost.
The clock alone measured 20 / 31 ns on both CPUs.
The allocation binaries count full requested sizes including reallocations
twice over 500 iterations. Simulated instructions use Callgrind differences
between 8 and 16 iterations for `Batch`, 500 and 1,000 for `Rpc32`,
divided by the additional iterations. The flamegraphs use 1,000 iterations.

In the [work data](trial-work.json), one line holds one implementation
and case. The row contains the smaller iteration count, both instruction
totals and two pairs of allocation totals (calls and bytes). The JSON
has the same values as the raw capture, with whitespace condensed.
The [short](paired.csv.gz) and [long](long.csv.gz) timing captures
retain all blocks, with [individual samples on CPU 4](paired-tails.json.gz)
and [CPU 2](long-tails.json.gz) kept separately.

## Replay

From the checkout root, the first command after setting `study`
prints every case. Its last eight lines list the wins, losses and
slower controls.

```sh
study="$PWD/docs/evidence/packed-prefix-20261214"
python3 -B "$study/prefix.py"
python3 -B "$study/recheck.py"
python3 -B "$study/recheck.py" --writes
python3 -B "$study/prefix.py" --variant separate
python3 -B "$study/prefix.py" --variant compact
python3 -B "$study/prefix.py" --variant guard
python3 -B "$study/prefix.py" --variant combined
python3 -B "$study/prefix.py" --variant split
python3 -B "$study/prefix.py" --variant nested
```

To repeat the comparison from scratch, use the pinned Git history,
Rust 1.100.0, protoc 35.1, Valgrind 3.24 and Python 3.12. The
[consumer](../../../tests/proof/codec_benchmark/Cargo.toml) pins
Prost and prost-build 0.14.4 with ThinLTO and one codegen unit.
Replace 2 with an allowed CPU other than the highest allowed CPU.

```sh
(
    set -eu
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/build.sh" trial
    cd samples
    python3 -B "$study/prefix.py" --profile base
    python3 -B "$study/prefix.py" --profile trial
    python3 -B "$study/prefix.py" --capture 2
    python3 -B "$study/recheck.py" --capture
    python3 -B "$study/recheck.py" --capture --writes
)
```

For the discarded versions, start fresh. Use `separate`, `compact`,
`guard`, `combined`, `split` or `nested`
in place of `trial` only in the build command, keep both `--profile`
steps and finish with `python3 -B "$study/prefix.py" --work`.

## Compatibility checks

In `TestAllTypesProto3`, the new regression test failed on base with
131,920 requested bytes. It overwrites the input before reading the
message. The unit test checks an empty run and custom validation,
two small integers including zero, an overlong encoding of 1, boolean
normalization, cloning and a truncated varint before a valid field.

```sh
cargo test --locked -p pbrs --test repeated_storage byte_packed_run
cargo test --locked -p pbrs --lib short_nonfinal_runs
```

The [upb oracle](peers.py) enumerates all 65,536 possible two-byte
payloads, followed by a fixed sample and another ID run. Google
protobuf 7.35.1 in Python accepted 32,768 and rejected 32,768.
protoc 35.1 separately checked the 121 combinations of eleven boundary
and example bytes. The [Rust check](peers.rs) compares both slice
and shared input, including canonical bytes and decoded IDs.
Both matched upb on all inputs. The oracle output had SHA-256
`03a362d8a65f2656b48a8d2728fbcd4ab0a1e506307c3bbb82e1455df67cdffd`.
Reproduce in a scratch checkout with `study` from [Replay](#replay).

```sh
(
    set -eu
    test ! -e tests/prefix_peers.rs
    PBRS_PACKED_ORACLE=$(mktemp)
    export PBRS_PACKED_ORACLE
    trap 'rm -f "$PBRS_PACKED_ORACLE" tests/prefix_peers.rs' EXIT
    python3 -B "$study/peers.py" > "$PBRS_PACKED_ORACLE"
    cp "$study/peers.rs" tests/prefix_peers.rs
    cargo test --locked -p pbrs --test prefix_peers
)
```

To check the first table, run the following in a scratch checkout
of each revision. Keep `study` pointing at this evidence directory.

```sh
(
    set -eu
    test ! -e tests/prefix_storage.rs
    trap 'rm -f tests/prefix_storage.rs' EXIT
    cat tests/repeated_storage.rs "$study/requests.rs" > tests/prefix_storage.rs
    cargo test --locked -p pbrs --test prefix_storage -- --nocapture --exact prefix_storage_probe
)
```

With [pinned Google sources](../../../vendor/google/SHA), cached
dependencies and the pinned runner, use the following commands.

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
cargo test --locked -p pbrs --test documentation
```

All 13 bundled files matched. The [Google v35.1 runner](conformance.json)
passed 5,631 binary and JSON cases and 909 text cases in each of two
required runs and one recommended run. It reported zero skips or
failures through Edition 2023. Edition 2024 remains open.

The [Rust compatibility run](../../../scripts/test-rust-out-shared.sh)
passed 248 checks in 19 upstream suites and one local suite, with seven
documented exclusions. Stable passed 383 focused tests. Rust 1.85.0
passed 334. The no-default build passed 17 storage tests. The embedded
target check, rustdoc with warnings denied, cargo-deny, formatting
and Clippy passed. No transport, Miri or fuzz run in this comparison.
All 13 code generation compatibility tests passed, including the
fresh offline gRPC consumer and a frozen packed setter.

## Next experiment

Start with `read1` on `Rpc32`. Trace each of the three requests for
344 bytes during parse and first access. Compare with the single
16-byte Prost allocation. Separate storage for the message, the
packed field and its decoded values. Check a shared input and four
IDs too. [Earlier attempts at small storage](../packed-small-storage-20261213/README.md)
show the tradeoffs for larger reads.

Retest `fullforward16` and `batchclone65536` with independent builds
before attributing the timing losses. Keep empty and split runs,
cached reads, field order and the entire clone cycle in the comparison.
A three-byte prefix before 64 KiB of fixed samples still requests
131,328 bytes in `Batch`. Check whether that is common in real inputs
before extending the inline representation.

Revert the runtime change if a supported parser disagrees with the
peer checks, or if the paired work comparison reproduces a rise above
1% in simulated instructions, allocation requests or requested bytes
in any pbrs case against this base.
