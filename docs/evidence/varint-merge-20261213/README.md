# How fast is merging a protobuf integer from bytes?

If you have encoded input and an existing generated message, use
[`merge_from_bytes`](../../guides/migration.md#how-do-i-merge-two-messages).
A four-byte ID that trailed Prost in [PK-19a](../scalar-merge-20261213/README.md)
now led by a small margin in this local run. Encoding a typed ID into a
reusable buffer before merging it still cost more CPU than Prost.

Check the saved results from the repository root with Python 3.

```sh
bash docs/evidence/varint-merge-20261213/replay.sh
```

## What changed?

PK-19b compared `2b9ccd49ee899978186e6a52f40a85a5168f22da` with
`8a8681824f7bc4dd8e7021816c5833776933ca3d`. The [wire decoder](../../../src/wire.rs)
already handles one- and two-byte varints inline. For longer integers,
the first two bytes necessarily have their continuation bits set.
The shared routine now combines those payload bits directly and starts
checking for the end at byte three. It updates the cursor once, including
on truncation and overflow.

[Before](base.svg), the shared routine used 50 of 135 simulated
instructions per four-byte merge. [After](trial.svg), it used 38 of 123.
[Passing an already sliced input](sliced.patch) cut that merge to 118
instructions but cost three extra on one-byte IDs and two on two-byte
IDs. That [trial](sliced.json) exceeded the 1% regression limit. We kept
the original call site. The [discarded profile](sliced.svg) and counters
are available separately.

## What did the generated consumer measure?

All numbers are **dev-loop**. Both sides call their public merge operation
on a pre-encoded byte slice and an existing generated `cases.Id`. Both
validate the input, keep the last complete ID and reuse the destination.
The driver verifies the final value, encoded bytes and pbrs cached size.
Widths below count the value only. Each occurrence also has a one-byte tag.
The mixed message uses [eight values of each width in shuffled order](widths.rs).

Each pair gives median process CPU ratios for CPUs 4 and 2. Above one
favors the denominator. The Prost 0.14.4 comparison uses the faster of
the two linked Prost controls per block. No row in this table reached 3×.

| Value bytes | Instructions before → after | Parent / new | Prost / parent | Prost / new |
| --- | ---: | ---: | ---: | ---: |
| 1 | 78 → 78 | 0.992 / 0.996 | 1.317 / 1.300 | 1.288 / 1.299 |
| 2 | 87 → 87 | 1.047 / 1.055 | 1.317 / 1.328 | 1.399 / 1.397 |
| 3 | 124 → 113 | 1.184 / 1.191 | 0.969 / 0.975 | 1.130 / 1.145 |
| 4 | 135 → 123 | 1.130 / 1.166 | 0.942 / 0.915 | 1.054 / 1.067 |
| 5 | 146 → 133 | 1.086 / 1.053 | 1.019 / 1.058 | 1.106 / 1.107 |
| 6 | 157 → 143 | 1.145 / 1.154 | 0.987 / 0.993 | 1.121 / 1.147 |
| 7 | 168 → 153 | 1.187 / 1.169 | 0.970 / 0.995 | 1.173 / 1.148 |
| 8 | 179 → 163 | 1.267 / 1.278 | 0.904 / 0.915 | 1.160 / 1.167 |
| 9 | 191 → 173 | 1.220 / 1.221 | 0.919 / 0.926 | 1.130 / 1.133 |
| 10 | 200 → 182 | 1.259 / 1.272 | 0.875 / 0.875 | 1.114 / 1.120 |
| 80 mixed | 7928 → 6992 | 1.134 / 1.136 | 0.999 / 0.985 | 1.134 / 1.126 |

The `width4` and earlier `wire1` labels both use ID 123456789. They repeat
one workload. Across those observations, the parent took 1.10–1.17× the
candidate's CPU time, and Prost took 1.04–1.07×. These ratios correspond
to 9–14% less CPU time versus the parent. In the `reuse1` control, which
also encodes the source into a reused buffer, the candidate still trailed
Prost at 0.88×. No measured wire merge allocated.

**One empty input slowed.** Reusing a buffer to encode and merge default
`Scalars` (`reuse0`) rose from 3.75 to 3.96 ns on CPU 4 and from 3.64
to 3.91 ns on CPU 2. Neither executable calls the changed routine on
this input. Both used 50 instructions and zero allocations, and the
unchanged Prost control slowed about 10% as well. Across the 23 rows,
the two linked Prost controls differed by over 2% on 11 and 7 rows.
The pairs reuse the same binaries on both CPUs. Recheck with independent
links before attributing small shifts to the decoder.

**Latency.** Each cell contains 16,384 individually timed observations.
The four-byte ID measured 30 / 31 ns at p50 / p99, close to the empty
clock measurement of 20 / 31 ns. For the 80-value message, pbrs moved
from 401 / 411 ns on both CPUs to 351 / 371 and 351 / 361 ns. The
faster linked Prost build measured 391 / 401 and 391 / 421 ns.
These local timings cannot establish the overall 3× target.

## Do the decoders agree?

[Run the check](peer.sh) against both commits with protoc 35.1 and
Python `protobuf==7.35.1` using upb. The [Rust consumer](peer.rs)
and [Python driver](peer.py) use `cases.Id` from the same schema,
merging into a message initially set to 42. Each input runs alone
and after a complete ID of 300. Compare resulting IDs on success
and rejection on error. The check includes every possible tenth byte.

```sh
work=$(mktemp -d)
bash docs/evidence/varint-merge-20261213/peer.sh "$work/peer"
bash docs/evidence/varint-merge-20261213/google.sh "$work/google"
```

The [Google Rust and C++ check](google.sh) parses whole messages.
It prepends the wire encoding of ID 42 to represent the same starting
value. It uses `protoc --decode` and Google's generated Rust/upb SDK
4.35.1-release from the dev-loop lockfile. The checks compare behavior,
without timing these different APIs.

[Both pbrs builds](peer.txt) agreed with Prost on all 572 inputs.
All five implementations accepted 44 complete values, including
padded zeros, and rejected 276 truncated or unterminated inputs.
On the remaining 252, the tenth byte terminated the varint but
exceeded 1. `pbrs` and Prost rejected those inputs. Google Rust/upb,
C++ protoc and Python upb retained the low 64 bits. This difference
predates the optimization. Keep it outside any parity claim.

The [generated regression](../../../tests/runtime.rs) also checks the
destination after an error. The earlier complete value remains visible
and serializes with the right size. An explicitly encoded zero replaces
it. The [reference decoder tests](../../../src/wire.rs) compare cursor
positions on success and failure, including nonzero offsets.

## Reproduce the measurements

Run on Linux with two allowed CPUs, Rust 1.100.0, protoc 35.1, Valgrind
3.24.0, Python 3.12 and both commits available locally. Choose an allowed
CPU other than the highest one for `REPEAT_CPU`. To reproduce the discarded
trial too, set `REPLAY_HELD=1` and install GNU patch.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/varint-merge-20261213/replay.sh "$work/run"
```

The [builder](build.sh) extends [the previous driver](../scalar-merge-20261213/merge.rs)
and uses one source path, thin LTO and one codegen unit for both
revisions. The only library file changed is `src/wire.rs`. Each CPU
ran 16 balanced, shuffled blocks. CPU 2 used four times as many merges
per block. The shared AMD EPYC 9V74 host reported zero CPU throttles
in both captures.

[Baseline](base.json) and [candidate](trial.json) use Callgrind's
difference between 1,000 and 500 iterations, divided by 500. A separate
allocator build counts requests. The [report](check.py) verifies them
against the [short](paired.csv.gz) and [long](long.csv.gz) timing runs
and the matching [short](paired-tails.json.gz) and [long](long-tails.json.gz)
latency captures. The matrix includes 12 earlier scalar controls.

## Gates and next steps

The repository [dev-loop comparator](../../../bench/devloop/src/main.rs)
[passed](devloop.txt) on the 23 exported measurements. All targeted
three- to ten-byte inputs used at least 8.8% fewer instructions.
Instructions, allocation requests and requested bytes held steady or
improved in every control. Wall time is secondary in this gate.
Syscalls, locks and copies were unmeasured. Revert on a changed value,
cursor or error, or a repeatable regression over 1% in a gated codec
counter.

The [Google v35.1 conformance run](conformance.json) on clean `8a86818`
passed 5,631 binary/JSON and 909 text cases per pass with zero skips or
failures through Edition 2023. All 248 tests in the 19 upstream and one
local shared suites passed. The deterministic varint campaign matched
the reference on 315,793 inputs. To repeat the main checks, use the
pinned protobuf checkout and compiler.

```sh
out=$(mktemp -d)
python3 -B docs/evidence/varint-merge-20261213/check.py --export "$out/reports"
cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
  compare --baseline "$out/reports/base.json" --current "$out/reports/trial.json"
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test differential_binary --test google_shared
PBRS_VARINT_BULK_N=250000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
bash scripts/regen-generated.sh --check
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
```

Next, isolate single-ID encoding into reused storage from the merge.
Vary values and field order, include an empty input, and measure several
independent links. Keep the existing ten-width and mixed reads as controls.
