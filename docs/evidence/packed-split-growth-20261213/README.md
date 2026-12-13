# When three bytes contain two integers

A packed `int64` sender can write the same field several times. For example,
`07 80 01` followed by `01 02 03` gives you 7, 128, 1, 2 and 3 in that
order. Repeat the first payload instead and you have four values. The
two messages have the same size. For the public API see
[parsing multiple runs](../../benchmarks.md#parse-a-field-sent-in-several-runs).

**Keep the current parser.** In the [automatic growth trial](trial.patch),
14 of 32 full reads saved an allocation request, but nine slowed by more
than 1% twice. Two of those nine saved a request. All 24 short reads
still lost to Prost.

**If you already know the number of values**, use
[`PackedI64::reserve`](../../../src/packed.rs) before the first
`append_bytes`. In this five-value example the unmodified runtime took
four requests for 224 bytes with `reserve(0)` and two for 144 bytes
with `reserve(5)`. The count includes creating the field, reserving,
appending both payloads and reading every value. These totals apply
to the slice API on this host. Generated parsers receive the bytes
without an application-supplied value count.

## Check it from a checkout

```sh
cargo test --locked -p pbrs --test repeated_storage packed_split_growth -- --nocapture
study=docs/evidence/packed-split-growth-20261213
python3 -B "$study/generated.py"
```

The first command runs the [integration tests](../../../tests/repeated_storage.rs)
for `PackedI64` and the generated `TestAllTypesProto3` parsers.
The Python script checks the saved measurements using only the standard library.
These **dev-loop** results cover the packed field API and generated
Rust bindings, categories A5 and A13. They cover neither direct C kernels nor
reflection or gRPC. See the [remaining gaps](../../gap-audit.md).

## What can we know before decoding?

A byte below `0x80` ends a varint. Every validated, nonempty payload
has a final terminator. Occurrences are independent, so we can prove a
minimum for each and add the two results. The hypothesis was that a
cheap proof of five values would let a lazy field start with eight
slots and avoid the first resize. Four values can fit in the initial
four slots even if the sender used long encodings.

- The [first attempt](scan.patch) searched for the fifth terminator.
  That saved a resize on five, but scanning cost [1,394 instructions](scan/sharesplit4/trial-profile.json)
  instead of [1,300](profiles/sharesplit4/base-profile.json) on four
  shared values. Eight pairs also rose from 4,081 to 4,217.
- The [second attempt](prefix.patch) inspected just the first three
  bytes and credited a nonempty suffix with one value. With eight IDs,
  long varints left too few early terminators to prove a fifth value.
  That case still made
  three allocation requests and took [1,917 instructions](prefix/sharesplit8/trial-profile.json).
- The [third attempt](trial.patch) checks for terminators in the first
  two bytes. If any bytes remain, the last byte terminates one value.
  A penultimate byte **inside that remainder** with its high bit clear
  proves one more. This needs at most three byte checks per run. It
  can underestimate the total. Normal vector growth handles the rest.

The trial only estimates capacity when a nonempty validated run follows
a lazy first run. Both payloads must be shorter than 16 bytes, below
the bulk decode threshold. The only built-in codec that opts into
preserving full-width varints here is `VarintI64`. Caller-owned vectors,
decoded fields and bulk inputs keep their existing reservation behavior.
Four values in two runs tell us nothing about whether a third run will arrive.

## Generated reads against Prost

Each operation takes the same slice or clones an existing `Bytes` handle,
decodes the complete message, sums every ID with wrapping addition and
drops the message. The two peers parse the same deterministic mix of
one-, two- and ten-byte encodings. The harness verifies every value,
canonical re-encoding and rejection of a truncated run before timing.
For odd splits the shorter half comes first. For three or eight runs,
the harness splits the values evenly.

These are the 20 small, multi-run cases. Requests include every growth
at its full new size. Bytes are cumulative requested bytes. The last
two columns give median paired process CPU ratios on logical CPUs 4 / 2.
Above 1 favors the trial. Each block uses the faster of the two linked
Prost 0.14.4 copies.

| Input | IDs / runs | Instructions | Requests | Bytes | pbrs before / trial | Prost / trial |
|---|---:|---:|---:|---:|---:|---:|
| shared | 4 / 2 | 1300 → 1279 | 2 → 2 | 136 → 136 | 0.946 / 0.940 | 0.420 / 0.422 |
| shared | 5 / 2 | 1709 → 1314 | 3 → 2 | 200 → 168 | 1.129 / 1.133 | 0.612 / 0.617 |
| shared | 6 / 2 | 1891 → 1497 | 3 → 2 | 200 → 168 | 1.106 / 1.131 | 0.643 / 0.650 |
| shared | 8 / 2 | 1935 → 1539 | 3 → 2 | 200 → 168 | 1.111 / 1.116 | 0.655 / 0.666 |
| shared | 6 / 3 | 2090 → 2070 | 3 → 3 | 200 → 200 | 0.967 / 0.950 | 0.537 / 0.543 |
| shared | 9 / 3 | 2555 → 2331 | 4 → 3 | 328 → 296 | 1.020 / 1.031 | 0.671 / 0.678 |
| shared | 12 / 3 | 2797 → 2571 | 4 → 3 | 328 → 296 | 1.027 / 1.009 | 0.694 / 0.702 |
| shared | 16 / 8 | 4081 → 4066 | 4 → 4 | 328 → 328 | 0.965 / 0.967 | 0.675 / 0.671 |
| shared | 24 / 8 | 4875 → 4600 | 5 → 4 | 584 → 552 | 1.000 / 1.008 | 0.767 / 0.770 |
| shared | 32 / 8 | 5437 → 5160 | 5 → 4 | 584 → 552 | 0.982 / 0.980 | 0.814 / 0.801 |
| slice | 4 / 2 | 1384 → 1366 | 3 → 3 | 176 → 176 | 0.952 / 0.960 | 0.412 / 0.420 |
| slice | 5 / 2 | 1793 → 1401 | 4 → 3 | 240 → 208 | 1.164 / 1.166 | 0.677 / 0.679 |
| slice | 6 / 2 | 1975 → 1584 | 4 → 3 | 248 → 216 | 1.160 / 1.142 | 0.651 / 0.626 |
| slice | 8 / 2 | 2019 → 1626 | 4 → 3 | 248 → 216 | 1.185 / 1.148 | 0.709 / 0.708 |
| slice | 6 / 3 | 2174 → 2157 | 4 → 4 | 248 → 248 | 0.988 / 0.978 | 0.534 / 0.536 |
| slice | 9 / 3 | 2640 → 2419 | 5 → 4 | 384 → 352 | 1.059 / 1.041 | 0.681 / 0.677 |
| slice | 12 / 3 | 2882 → 2659 | 5 → 4 | 392 → 360 | 1.047 / 1.049 | 0.723 / 0.727 |
| slice | 16 / 8 | 4176 → 4164 | 5 → 5 | 424 → 424 | 0.991 / 0.999 | 0.618 / 0.624 |
| slice | 24 / 8 | 4970 → 4698 | 6 → 5 | 704 → 672 | 1.008 / 1.014 | 0.756 / 0.757 |
| slice | 32 / 8 | 5540 → 5266 | 6 → 5 | 736 → 704 | 0.975 / 0.986 | 0.775 / 0.779 |

Across all **32** full reads, the trial and baseline both reached 3×
Prost in **zero** cases. The 24 inputs with 4–32 IDs all lost to Prost.
The trial reached 1.16–1.50× Prost on six 256-ID cases. The
1,024- and 1,025-byte frame controls reached 2.65–2.71×. They
overwrite one scalar many times before reading a single packed ID.

**Why hold the change?** All 14 targeted cases saved one allocation
request and 32 bytes. In [the original five-value profile](profiles/sharesplit5/base-1000.svg),
`RawVec::grow_one` took 440 of 1,709 instructions per read, including
262 in `realloc`. It disappeared in [the trial](profiles/sharesplit5/trial-1000.svg).
`append_validated` fell from 802 to 449 instructions. Both builds took
114 instructions for validation. The CPU gains in the two-run cases
with five, six and eight values were 1.11–1.19× against pbrs.

Yet nine cases slowed by more than the [1% limit](../../plan/world-class/README.md#scoreboard)
in **both** captures. Four IDs in two runs and six IDs in three runs
regressed for both input types. So did 32 IDs in eight runs, even
though those saved a request. Eight pairs from shared input also
slowed. Both padded frames lost 6–7% with unchanged instruction counts.
The seven other controls and one read-and-push case had no repeated
slowdown above 1%. The [wide allocation sweep](generated/allocations.json)
and [shared owner check](generated/owners.json) were unchanged.

The [first capture](generated/paired.json) and [longer repeat](generated/long.json)
record executable hashes and zero CPU throttle events. Each uses
16 paired blocks with shuffled cases and alternating build and peer
order. The repeat quadruples batch sizes. The two copies of Prost
differed by over 2% on 20 and 18 of 32 full reads respectively.
Treat small timing differences cautiously. The [batch](generated/paired.csv.gz)
and [repeat](generated/long.csv.gz) include process CPU and wall time.
Separate builds count allocations. Callgrind differences between
500 and 1,000 iterations remove constant harness costs.

### Warm latency

Each entry is p50 / p99 in ns. The [first sample](generated/paired-tails.json.gz)
and [repeat](generated/long-tails.json.gz) each contain 16,384 individual
operations per case, peer and build. They include clock overhead
of 20 / 31 ns. The Prost column uses the trial-linked copy.

| Shared input | CPU | pbrs before | Trial | Prost |
|---|---:|---:|---:|---:|
| 4 values, 2 runs | 4 | 121 / 161 | 130 / 151 | 60 / 70 |
| 4 values, 2 runs | 2 | 121 / 170 | 130 / 150 | 60 / 100 |
| 5 values, 2 runs | 4 | 130 / 151 | 120 / 160 | 80 / 101 |
| 5 values, 2 runs | 2 | 130 / 161 | 120 / 151 | 80 / 101 |
| 16 values, 8 runs | 4 | 241 / 271 | 250 / 291 | 170 / 210 |
| 16 values, 8 runs | 2 | 241 / 440 | 250 / 370 | 170 / 301 |

## Compatibility checks

[The tests and API guide](https://github.com/mingley/pure-protobuf/commit/98e07e0a1468cd3e29207c7ce71347f31fa0a864)
keep the runtime code from `b8403d8`. Both public Rust parsers,
protoc 35.1 and Python protobuf 7.35.1 with upb canonicalize the second
run's overlong 2 to `02`. They reject the first run ending in `80`
even when the next run starts with `01`. Recheck from the repository
root with those peers installed.

```sh
python3.12 -B docs/evidence/packed-split-growth-20261213/verify_split.py
cargo test --locked -p pbrs --doc 'Packed<C>::reserve'
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage \
  --test differential_binary --test google_shared --test codegen_compat
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only,std
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --locked -p pbrs --no-deps
cargo deny --offline --locked --workspace check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
```

On the checked source, stable Rust passed 382 library and integration
tests in the listed set. Rust 1.85 passed 320 in the smaller set.
The [Google report](conformance.json) covers Edition 2023 and earlier.
Each required pass and the recommended pass completed 5,631 binary/JSON
and 909 text cases. The upstream entry point passed 248 tests across
19 Google suites and one local suite with its documented exclusions.
The bare-metal target was compile-checked. The offline dependency check
used a local advisory snapshot and reported duplicate versions of
`hashbrown` and `syn`. No new unsafe code, dependencies or CI jobs.
No Miri, independent user study or dedicated-host comparison here.

## Next experiment

Start with the [four-value profile](profiles/sharesplit4/base-1000.svg)
and [eight pairs](profiles/shareeight16/base-1000.svg). Both begin
with exactly four IDs. Test separating initial allocation from counting
by using only the usual four slots for two short, nonempty runs.
Measure how much of the first growth disappears without inspecting any
payload bytes. Compare against the same 32 reads and controls before
adding a second heuristic. Keep validation errors, custom decoder
failures, owner lifetimes and caller storage covered. Reject any change
that increases requested storage or repeats a primary slowdown over 1%.

## Collect another comparison

Build in an empty directory from a full checkout. This run used Linux
x86-64 on a shared AMD EPYC 9V74, Rust 1.100.0, Python 3.12, protoc 35.1,
GNU patch and Valgrind 3.24. The [build script](build.sh) takes the runtime
from [`b8403d8`](https://github.com/mingley/pure-protobuf/commit/b8403d82f9dd4d6f44a28b8ee01bf90da65088f6)
and applies only the indicated patch for the second build. Both builds
use the same generated [consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
with ThinLTO and one codegen unit. The [workload patch](proof.patch)
adds odd splits and equal thirds and keeps the value count identical for
batch measurements and individual timings. The [source digest](proof.sha256) checks the consumer.

Replace 2 with an allowed logical CPU other than the highest available.
Avoid concurrent builds while collecting samples.

```sh
set -eu
study="$PWD/docs/evidence/packed-split-growth-20261213"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh" base
bash "$study/build.sh" trial
cd trial
python3.12 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3.12 -B "$study/generated.py" --capture 2
```

To replay just the earlier instruction profiles, use a fresh directory
for each alternative, run `build.sh base` and then `build.sh scan` or
`build.sh prefix`. Each writes the alternative profiles under
`trial/profiles/`. These two alternatives stopped at the screening step.
