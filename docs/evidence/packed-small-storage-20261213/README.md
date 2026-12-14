# Where do small packed reads allocate?

**Keep the current storage layout.** Two ways to put short payloads
in the field's existing allocation and a one-byte static table each
saved an allocation on their targets. All three made other reads slower.
The [new tests](https://github.com/mingley/pure-protobuf/commit/e1a8c9aec148231d3fa9005ce56d9c56de95c937)
exercise input lifetimes, validation and allocation limits. The patches
here are experiments. They are outside the runtime build.

## Choosing an input

For one packed ID, do you care more about allocation requests or CPU
time? On [the same generated message](../../../proto/codec_cases.proto),
the current pbrs parser made one fewer request with an already shared
`Bytes` buffer. Borrowing a slice took less CPU.

| Caller keeps the input | Requests / bytes through first read | CPU 4 | CPU 2 |
|---|---:|---:|---:|
| `Ids::parse(input.as_ref())` | 3 / 160 | 54.26 ns | 54.73 ns |
| `Ids::parse_bytes(input.clone())` | 2 / 136 | 83.76 ns | 85.15 ns |

These local **dev-loop** medians cover borrowing or cloning the input,
parsing, summing and dropping a fresh message. See `slicesingle1` and
`sharesingle1` in the [first capture](generated/paired.csv.gz) and
[repeat](generated/long.csv.gz). Constructing the input is outside the
measurement. This comparison does not measure transferring ownership of
your only handle. If you can do that, include it in your application
benchmark.

## Reproduce the comparison

From a checkout, run these with Python 3.12 and the pinned stable toolchain.
The first command checks allocation counts independently of timing. The
second shows every paired comparison and the third exercises the public
generated parsers.

```sh
study=docs/evidence/packed-small-storage-20261213
python3 -B "$study/check_stages.py"
python3 -B "$study/reads.py"
cargo test --locked -p pbrs --test repeated_storage small_packed_runs -- --nocapture
```

## Hypothesis

The [previous study](../packed-first-allocation-20261213/README.md#next-experiment)
found three allocation requests for a single packed ID on borrowed input.
This parser retains the payload for lazy decoding. Could storing a short
copy where the field already holds its `Wire` save an allocation without
growing the message? The targets are complete reads of one to sixteen
bytes of packed `int64` values from slices, including mixed widths. The
categories are A3 parse, A5 parse and touch, and A13 allocations.

The [experiment](trial.patch) changes only the private representation
of the first lazy run. A copied payload up to 16 bytes fits in the box
that would otherwise hold a window. Larger copies still use `Wire`.
One decoder block provides a simple bound. We did not tune this cutoff.
This still copies the payload. The [wire counters](../../../src/copy_counts.rs)
count private `Arc` copies on input. They cannot report all copied bytes.

## Allocation requests by stage

The [consumer](phases.rs) builds both readers from the same [schema](../../../proto/codec_cases.proto).
On this x86-64 host each generated `Ids` occupies 24 bytes. A pbrs
`PackedI64` field occupies 8 bytes. The empty message has no heap
allocation in either reader. The box allocated for a nonempty field
occupies 104 bytes in both pbrs builds.

Each cell shows successful allocation requests / bytes requested,
including the new size for each reallocation. Peak and retained memory
are separate. Input construction is outside the probe.
Both peers borrow the same slice or clone the same already shared
`Bytes` handle. These figures are for one or four one-byte IDs.

| Input | Reader | Parse | First sum | Second sum | Drop |
|---|---|---:|---:|---:|---:|
| Slice | pbrs baseline | 2 / 128 | 1 / 32 | 0 / 0 | 0 / 0 |
| Slice | pbrs trial | 1 / 104 | 1 / 32 | 0 / 0 | 0 / 0 |
| Shared | pbrs either | 1 / 104 | 1 / 32 | 0 / 0 | 0 / 0 |
| Both | Prost 0.14.4 | 1 / 32 | 0 / 0 | 0 / 0 | 0 / 0 |

See the [baseline](base-stages.csv) and [trial](trial-stages.csv).
The parser can copy just the first payload when it ends the input and
no earlier field has requested a backing buffer. Appending an empty
occurrence (`0a 00`) leaves the values unchanged, but the first run now
uses a window into the full message. The `slice-extra` rows show no
saving. Neither do the shared cases or the 17-byte control.

The [stage check](check_stages.py) compares 56 rows per build, including
the [one-byte follow-up](single/trial-stages.csv).
It verifies that the second read and drop allocate nothing and that
the parse and read counts agree with the independent
[allocation batches](generated/paired.csv.gz) for the six matching
nonempty single-run slice sizes.

## Generated reads against Prost

These are local **dev-loop** measurements. Both peers parse, sum every
ID on the first read and drop the message. The `Ids` fixtures check
values, canonical bytes and rejection of an incomplete run before
timing. The two [padded `Rpc` frames](../packed-share-20261213/ownership.rs)
check matching sums of the scalar and packed values. They use shared
inputs of 1,024 and 1,025 bytes.
The [48 cases](reads.py) keep the previous 40 and add mixed-width
single runs of one, four and nine values in both ownership modes,
plus 15- and 17-byte payloads. We count a 3× result only when CPU
and wall time both meet it in both captures.

The baseline and trial each reached **0/48** at 3× and trailed Prost
on **38/48**. The 11 short slice reads saved one allocation request
and 169 instructions each. Single-width rows use the `read` workloads.
Mixed fixtures use `slicesingle` with the same values as `sharesingle`.
The timing columns show median paired CPU ratios on
logical CPUs 4 / 2. A ratio above one favors the trial.

| Single run from a slice | Instructions | Current / trial | Prost / trial |
|---|---:|---:|---:|
| One one-byte ID | 920 → 751 | 1.010 / 1.051 | 0.343 / 0.347 |
| Four one-byte IDs | 1,003 → 834 | 1.062 / 1.080 | 0.457 / 0.472 |
| Nine one-byte IDs | 1,887 → 1,718 | 1.093 / 1.090 | 0.798 / 0.812 |
| Ten one-byte IDs | 1,915 → 1,746 | 1.087 / 1.095 | 0.815 / 0.827 |
| Fifteen one-byte IDs | 2,046 → 1,877 | 1.072 / 1.061 | 0.868 / 0.867 |
| Sixteen one-byte IDs | 1,056 → 887 | 1.131 / 1.142 | 1.749 / 1.716 |
| Four two-byte IDs | 1,065 → 896 | 1.131 / 1.142 | 0.648 / 0.660 |
| One nine-byte ID | 1,055 → 886 | 1.115 / 1.124 | 0.418 / 0.430 |
| One negative ID | 1,071 → 902 | 1.115 / 1.107 | 0.423 / 0.421 |
| Mixed fixture, one ID | 921 → 752 | 1.070 / 1.050 | 0.364 / 0.358 |
| Mixed fixture, four IDs | 1,172 → 1,003 | 1.166 / 1.132 | 0.627 / 0.611 |
| Seventeen one-byte IDs (control) | 1,640 → 1,649 | 0.996 / 1.000 | 1.175 / 1.141 |

### What changed on one ID?

The [baseline profile](base-1000.svg) includes 110 instructions per read
in `Wire::from_slice`. That call disappears in the [trial](trial-1000.svg).
Dropping `PackedInner` falls from 173 to 92 instructions. Validation
remains at 21. These are inclusive counts. Callgrind uses the difference
between 500 and 1,000 operations to obtain
[baseline](base-profile.json) and [trial](trial-profile.json) totals.
New instructions elsewhere offset some of the saving.

Timing the four two-byte IDs separately, p50 / p99 went from 80 / 130
to 70 / 90 ns on [CPU 4](generated/paired-tails.json.gz) and 80 / 120 to
70 / 101 ns on [CPU 2](generated/long-tails.json.gz). With 15 one-byte IDs,
the median stayed at 120 ns and p99 rose 10 ns in both captures. Each
measured distribution contains 16,384 reads. The clock alone took
20 / 31 ns at p50 / p99. Small shifts need independent confirmation.

### Which reads got slower?

Six full reads slowed by over the [1% limit](../../plan/world-class/README.md#scoreboard)
on **both** CPUs. All six also missed the limit in a longer repeat.
The controls used the same executables with 24 paired blocks per CPU.
The table compares the current parser with both implementations using
the same six inputs. The entries are current / trial CPU ratios.

| Input | IDs | Runs | Initial | Longer repeat | Separate function |
|---|---:|---:|---:|---:|---:|
| Slice | 9 | 1 | 0.968 / 0.965 | 0.9704 / 0.9656 | 0.9837 / 0.9854 |
| Slice | 16 | 1 | 0.984 / 0.985 | 0.9861 / 0.9822 | 0.9670 / 0.9793 |
| Slice | 256 | 1 | 0.979 / 0.981 | 0.9829 / 0.9799 | 0.9927 / 1.0082 |
| Slice | 16 | 8 | 0.981 / 0.973 | 0.9853 / 0.9874 | 1.0103 / 1.0074 |
| Shared | 6 | 3 | 0.981 / 0.977 | 0.9820 / 0.9850 | 0.9862 / 0.9625 |
| Shared | 24 | 8 | 0.981 / 0.970 | 0.9860 / 0.9896 | 0.9860 / 0.9785 |

Shuffling the cases and alternating the order of the builds in each
pair limits ordering effects. The [first capture](generated/paired.json)
and [four times longer repeat](generated/long.json) used 16 paired
blocks each and recorded no throttle events. To compare with Prost,
we used the faster of its two linked copies per block. The copies
differed by over 2% in 21 and 17 full reads respectively. The results
are sensitive to the build. The data do not establish the cause of
the six repeated slowdowns.

The [separate-function version](outlined.patch) moves just the copy into
a function the compiler cannot inline. It had identical allocation
counts for all 56 inputs, and used [763 instructions](outlined/trial-profile.json)
for one ID. Four of the six regressions persisted on both CPUs.
We stopped after the ten controls and skipped a second full sweep.

A [third variant](single.patch) keeps the original field layout. For a
payload of exactly one byte it uses a static table of all 256 bytes.
The [per-stage counts](single/trial-stages.csv) changed in only one row.
The [one-ID profile](single/trial-1000.svg) fell from 920 to 749
instructions. On four one-byte IDs the [counts](instructions.csv) rose
from 1,003 to 1,015 (+1.20%). On 16 one-byte IDs they rose from 1,056
to 1,068 (+1.14%). Both exceed the 1% limit. In the ten-case repeat the table saved
CPU time on one ID, but four one-byte IDs took 4–6% longer. This version also stopped
after the ten controls. Neither follow-up has a full-read score or tail
samples across the 48 cases.

The [control script](controls.py) repeats all six slow cases and
four short reads with the original compiled programs. It checks SHA-256
digests for the [first version](generated/controls.json),
[separate function](outlined/controls.json) and [single byte](single/controls.json).
For the original pair it also checks that the binaries match the
48-case run. Replay all three from the checkout.

```sh
study=docs/evidence/packed-small-storage-20261213
for run in generated outlined single; do
  python3 -B "$study/controls.py" --results "$study/$run"
done
```

## Next experiment

A single ID still takes a 104-byte box in pbrs. The representation holds
a payload and [two caches](../../../src/packed.rs) even when the caller
never encodes or edits the message. Test how much of that state needs to
exist at the same time. Start with a size and allocation breakdown for
parse, mutation, serialization and clone on a single ID and a sparse
message. Account for the cost of new allocations if encoding needs a
second buffer. Preserve the pointer-sized empty field, eager
validation, lazy decoding, canonical output and shared-frame release behavior. Compare
first encode, cached encode, first edit and full read before accepting a
layout change.

## Correctness and compatibility

The [generated parser test](../../../tests/repeated_storage.rs)
overwrites and drops borrowed input, drops the original shared owner,
then edits a clone before the first read. It checks canonical output for
an overlong final value and verifies that no allocation is needed on
the second read. The [packed tests](../../../src/packed/wire_tests.rs)
exercise a failed append, a valid merge and all 256 one-byte inputs
through a built-in varint codec and a custom codec.

At [`e1a8c9a`](https://github.com/mingley/pure-protobuf/commit/e1a8c9aec148231d3fa9005ce56d9c56de95c937)
the runtime matches the baseline. These commands also check older
generated clients, both Rust parser entry points, the minimum Rust
version and the official Google runner. The independent
[short-input examples](../packed-first-allocation-20261213/README.md#the-tenth-byte)
require the listed Google tools and cached Cargo dependencies.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test differential_binary --test google_shared --test codegen_compat
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo test --locked -p pbrs --doc
RUSTDOCFLAGS='-D warnings' cargo doc --locked -p pbrs --no-deps
cargo deny --offline --locked --workspace check
bash docs/evidence/packed-first-allocation-20261213/rust-peers.sh
python3.12 -B docs/evidence/packed-first-allocation-20261213/short_peers.py
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
```

On the checked source, stable Rust passed 387 library and integration
tests in the listed set. Rust 1.85 passed 325 in the smaller set.
The [Google report](conformance.json) covers Edition 2023 and earlier.
Each required pass and the recommended pass completed 5,631 binary/JSON
and 909 text cases. The upstream entry point passed 248 tests across
19 Google suites and one local suite with seven documented exclusions.
The bare-metal target was compile-checked. The offline dependency check
used a local advisory snapshot and reported duplicate versions of
`hashbrown` and `syn`. No new unsafe code, dependencies or CI jobs.
No Miri, independent user study or dedicated-host comparison here.

## Capture on another host

Use a full checkout with history. The [driver](build.sh) exports
[`9c51f10`](https://github.com/mingley/pure-protobuf/commit/9c51f10c76da58ccefb0a4bc96f80c92a0e7b95c)
and checks the generated workload against the
[previous source digest](../packed-split-growth-20261213/proof.sha256).
It applies the trial in the exported copy. The [stage probe](phases.sh)
uses the proof binary's allocator and generated Rust modules.
Pick a second allowed logical CPU other than the highest one. The
example uses CPU 2. Start in the repository root.

```sh
set -eu
study="$PWD/docs/evidence/packed-small-storage-20261213"
prior="$study/../packed-first-allocation-20261213"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh" base
bash "$prior/profile-short.sh" base
bash "$study/phases.sh" base
bash "$study/build.sh" trial
bash "$study/phases.sh" trial
cd trial
bash "$prior/profile-short.sh" trial
python3.12 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3.12 -B "$study/reads.py" --capture 2
```

The raw batches and tail samples land in `$work/trial`. Compare
`$work/base-stages.csv` and `$work/trial/trial-stages.csv`. Fresh
timings vary with CPU scheduling and binary layout. The saved runs
used Rust 1.100.0, ThinLTO, one codegen unit, protoc 35.1, Python
3.12, GNU patch and Valgrind 3.24 on a shared Linux x86-64 host (AMD EPYC 9V74).

To repeat the control runs, add the following command from
`$work/trial` after the full capture.

```sh
python3.12 -B "$study/controls.py" --capture 2
```

Run each of the two narrower comparisons in a clean scratch directory.
Set `study` and `prior` as above. Only the first version ran the broad
comparison. These commands capture the instruction profiles, stage
counts and ten paired timing controls.

```sh
for variant in outlined single; do
  (
    work=$(mktemp -d)
    cd "$work"
    bash "$study/build.sh" base
    bash "$prior/profile-short.sh" base
    bash "$study/phases.sh" base
    bash "$study/build.sh" "$variant"
    bash "$study/phases.sh" trial
    cd trial
    bash "$prior/profile-short.sh" trial
    python3.12 -B "$study/controls.py" --capture 2
  )
done
```
