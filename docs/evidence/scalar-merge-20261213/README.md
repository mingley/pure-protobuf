# How much work does a generated message merge do?

Try [the Timestamp example](../../guides/migration.md#how-do-i-merge-two-messages)
if you already have a typed message. If your input is a byte slice, use
`merge_from_bytes`. Decoding it just to access the typed path adds work.

## What changed?

PK-19a targets the temporary encoding and second parse in generated
`MergeFrom`. At `be667318cb2385ece9b24e01fc930ffb69937e2a` a populated
Timestamp made one allocation in the [allocation test](../../../tests/repeated_storage.rs).
At `2baf2faf30dfccd4c2a8a6a1c7b72c14cf87f1ca` it made zero.

The [generator](../../../src/codegen/messages.rs) supplies the binary
writer's presence checks to the [runtime](../../../src/gen_support.rs).
For a nonempty message with only implicit, singular numeric, Boolean or
open enum fields in direct storage, it copies present fields and
invalidates the destination's cached size. The destination keeps its
unknowns. A source with unknowns uses the existing wire merge. So do
explicit presence, oneofs, extension ranges, closed enums, cold storage
and older generated code. Regenerate with a matching runtime to opt in.

## How to read the numbers

All results here are **dev-loop**. The [driver](merge.rs) uses generated
Rust types for [the same schema](../../../proto/codec_cases.proto).
Each run merges one warmed, borrowed source repeatedly into an existing
destination. The first merge can change values. Later merges repeat that
update. The driver checks the final encoding and cached size against
Prost 0.14.4. Neither path clones or constructs a destination per operation.

* `typed` starts with a typed source. Pbrs calls `merge_from(src.as_view())`.
  The Prost [merge API](https://github.com/tokio-rs/prost/blob/13646cde7eab75c81b3047767aa0a86e7dbecf12/prost/src/message.rs#L126)
  accepts bytes, so this row includes `encode_to_vec` each time.
* `reuse` starts with a typed source and reuses a right-sized byte buffer
  to encode and then parse on both sides. Compare this Prost path with
  direct pbrs as well when scratch space is available.
* `wire` starts with the same pre-encoded slice on both sides and includes
  validation. Neither side encodes the source.

`1` means a nonzero `Id`. The other cases use `Scalars` with six populated
fields (`6`), two populated fields including open enum number 777 (`2`),
or all defaults (`0`). The clock control measures timing overhead.

## Which cases reached 3×?

Each cell gives median paired **process CPU** ratios on CPUs 4 and
2 of a shared AMD EPYC 9V74. Above one favors the candidate. The first
comparison uses the previous pbrs, then each Prost column takes the faster
of the two linked Prost builds per block. Each CPU ran 16 balanced blocks
in shuffled order. CPU 2 used four times as many operations per block.

| Typed input | Previous / new | Prost fresh buffer / new | Prost reused buffer / new | Instructions before → after | Requested bytes before → after |
| --- | --- | --- | --- | --- | --- |
| ID | 18.33 / 18.44 | 15.02 / 15.10 | 9.65 / 9.76 | 368 → 17 | 5 → 0 |
| Six fields | 9.07 / 9.20 | 14.92 / 14.99 | 11.09 / 11.17 | 621 → 51 | 22 → 0 |
| Two fields | 6.03 / 6.10 | 9.52 / 9.55 | 6.77 / 6.83 | 332 → 46 | 5 → 0 |
| Defaults | 2.01 / 2.01 | 3.34 / 3.43 | **1.88 / 1.89** | 88 → 44 | 0 → 0 |

The three nonempty typed inputs each saved one allocation. On six fields,
[the baseline profile](base.svg) spent 47.7% of instructions in parsing
and 27.2% in writing, including callees. Both disappear from the
[candidate profile](trial.svg). The all-default source still checks every
field and invalidates the destination size. Test whether a cached source
size of zero can skip both steps without delaying nonempty updates.

Each latency distribution contains 16,384 individually timed merges.
The new direct merges measured 20 / 31 ns at p50 / p99 on both CPUs,
the same as the clock control. The six-field Prost fresh-buffer path
measured 70 / 100 ns and 70 / 101 ns. The timer floor prevents a precise
latency ratio. The [raw short](paired-tails.json.gz) and
[long](long-tails.json.gz) samples include every peer and control.

## Byte inputs and trade-offs

None of the eight symmetric `reuse` and `wire` cases reached 3× on both CPUs.
The nonzero ID lost to Prost in both, at 0.80–0.81× with a reused buffer
and 0.96× with pre-encoded bytes. Both sides allocated zero times.
The [short](paired.csv.gz) and [long](long.csv.gz) samples show five
repeatable slowdowns over 1% versus the parent in this executable.
The following ratios are old pbrs CPU divided by new pbrs CPU.

| Control | CPU 4 | CPU 2 |
| --- | ---: | ---: |
| Reuse, ID | 0.942 | 0.952 |
| Reuse, two fields | 0.977 | 0.983 |
| Reuse, six fields | 0.943 | 0.937 |
| Wire, ID | 0.924 | 0.923 |
| Wire, six fields | 0.967 | 0.952 |

The [separate consumer](controls.sh) omits both typed call sites.
[Its paired data](controls.json) did not repeat any of those five
slowdowns across both CPUs. A different case, `wire2`, lost 3.8% and
1.9% in process CPU. The pre-encoded ID lost under 1% on CPU 4 and
improved on CPU 2. The two runs on each consumer share one pair of
binaries. This cannot isolate code layout or establish a general speedup
for any byte-input operation.

For a stronger control, [rebuild at the same path](same-path.sh).
The script verifies a fresh link and the generated scalar specialization.
The two original byte-only executables differed in 2,264 of 312,278
bytes in `.text`. Building the changed source at the baseline path
produced [identical executable code](paths.txt) in that section.
This isolates a build-path effect in the byte-only consumer. The five
mixed-executable losses remain open. Recheck them with fixed source
paths and independent link layouts.

## Regression check

The stock [comparator](../../../bench/devloop/src/main.rs) passed for
all 12 cells in [the exported measurements](devloop.py). Read
[the result](devloop.txt) or check the saved data from the repository
root with the pinned protoc and protobuf source available.

```sh
out=$(mktemp -d)
python3 -B docs/evidence/scalar-merge-20261213/devloop.py "$out/export"
cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
  compare --baseline "$out/export/base.json" --current "$out/export/trial.json"
```

Instructions improved by 50–95% for typed input and held steady for all
eight byte controls. Neither allocation counts nor requested bytes grew.
The comparator treats elapsed time as secondary. The independent CPU
ratios above show costs that this gate misses. Syscalls, locks and copies
were unmeasured. Roll back on a wire mismatch, a lost allocation guarantee
or a repeatable increase above 1% in a gated codec counter. Before making
broader speed claims, retest varying inputs across independent links and
hold out representative applications.
## Reproduce or inspect the run

Run this from the repository root to check the stored results. It uses
the Python standard library and reads both CPUs' raw samples. No compiler
or network access is needed.

```sh
bash docs/evidence/scalar-merge-20261213/replay.sh
```

For a fresh local run, use a Linux machine with two allowed CPUs, both
commits available to Git, Rust 1.100.0, protoc 35.1, Python 3.12,
Valgrind 3.24.0 and GNU binutils. Choose an allowed CPU other than the
highest one for `REPEAT_CPU`.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/scalar-merge-20261213/replay.sh "$work/run"
```

[Build](build.sh) each revision with the same proof crate, thin LTO and
one codegen unit. Each executable contains both peers. Use a separate
counting-allocator build. [Profile](profile.sh) only the measured loop
with Callgrind, using the existing `packed_window` marker. The instruction
counts subtract the 500-operation total from the 1,000-operation total
and divide by 500. The [baseline](base.json) and [candidate](trial.json)
include the binary hashes. The [report](report.py) checks them against the
paired run and both sets of latency samples. These are local diagnostics
for an operation outside the stock dev-loop executable.

## Correctness checks

```sh
bash scripts/regen-generated.sh --check
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test codegen_compat --test differential_binary --test google_shared
cargo test --locked -p pbrs --test plugin --test pbrs_build --test onboarding
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo test --locked -p pbrs --test documentation
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
```

Use `protoc` on `PATH` and leave `PROTOC` unset for the onboarding suite.
Two tests check the missing-compiler error with a filtered `PATH`, then
run a generated client. An absolute `PROTOC` bypassed that filter on
the first attempt. Both passed once the override was removed.
After the standard suites run these pinned cases separately.

```sh
cargo test --locked -p pbrs --test onboarding adapter_descriptor_sets_match_pinned_protoc_and_generated_output -- --exact --ignored
PATH="$PROTOC_36_BIN:$PATH" cargo test --locked -p pbrs --test plugin edition2024_ -- --ignored
```

The descriptor test used 35.1 and the two preview tests used 36.1.
Both debug toolchains passed the same 306 library, runtime and storage
tests. After the first parallel Rust 1.85 build ran out of memory,
`CARGO_BUILD_JOBS=1` succeeded. The allocation test, [wire comparisons](../../../tests/runtime.rs)
and the guide example check size invalidation, implicit zeros, signed
zero, NaN bits, unknown field order and mutable views. The 19 upstream
shared Rust suites and the local regression suite passed 248 tests with
the repository's documented exclusions.

The [v35.1 conformance record](conformance.json) pins the clean source
revision. Both required passes and the recommended pass each reported
5,631 binary/JSON and 909 text successes, no failures and no skips.
The runner covers up to Edition 2023. The preview checks exercise
descriptor generation and compiler diagnostics only.
