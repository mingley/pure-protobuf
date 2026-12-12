# Parsing mixed and split packed integers

**PK-04m and PK-04n · December 12, 2026 · local dev-loop results**

For 256 mixed `int64` IDs in one packed field, parsing and dropping a
generated message took **147 ns** of process CPU time, down from 363 ns.
Parsing and summing the same IDs took **851 ns**, down from 1,072 ns.
The first operation can leave values encoded. The second has to read them.

[Use the Rust accessor](../../benchmarks.md#read-packed-integers-from-a-complete-message) ·
[Check compatibility](#compatibility) · [Replay the results](#replay) ·
[Choose the next case](#next-experiment)

## What changed

[`0c9f4b3`](https://github.com/mingley/pure-protobuf/commit/0c9f4b374427de4850699126d0af64b75195b8d7)
combines two changes to the same parsing path.

- **Validation** still happens before the parser returns. On longer
  mixed runs the runtime combines four 16-byte continuation masks.
  Each 64-byte window overlaps the next by nine bytes, so every potential
  tenth byte is checked. The [boundary proof](../../unsafe-invariants.md#112-classification-soundness-safe-code-shared-by-all-targets)
  covers overflow and the unfinished suffix. The new loop uses safe Rust.
- **Storage** depends on what the caller has. Regenerated bindings
  retain a window for the first shared payload. A final borrowed
  payload can keep just its own bytes. The parser merges later runs
  from the input slice and reuses the field allocation. Existing
  generated callers can keep using `append_wire`. Regenerate with the
  matching runtime for the new storage path.

## Comparison with Prost

The baseline is [`dd865c8`](https://github.com/mingley/pure-protobuf/commit/dd865c8eba4cb93e01867890a501d3c84a802830).
The [generated consumer](../packed-segments-20261212/segments.rs)
gives both libraries the same borrowed input and creates a fresh owned
message. Before timing it checks decoded values, emitted bytes, edits
and rejection of a truncated segment against Prost 0.14.4. A quarter
of the mixed IDs are negative. A full read sums all values and a
subsequent append adds two values. The [controls](../packed-wide-reads-20261211/measure_reads.py)
use an independently linked executable with other width distributions
and a cached getter.

Each ratio is the median of paired times. Larger is faster for the
new parser. The Prost column uses the faster of the two linked Prost
times in each block. Columns with two ratios show CPU 4 then CPU 2.

| Generated operation | CPU ns before → after on CPU 4 | Speed vs previous pbrs | Speed vs Prost | Allocation requests | Callgrind instructions |
|---|---:|---:|---:|---:|---:|
| Parse 256 mixed IDs, one run | 363 → 147 | 2.50× / 2.45× | 6.32× / 6.28× | 2 → 2 | 3,404 → 1,694 |
| Read all 256 mixed IDs | 1,072 → 851 | 1.26× / 1.28× | 1.11× / 1.11× | 4 → 4 | 17,264 → 15,554 |
| Parse 16 mixed IDs, one run | 70 → 63 | 1.11× / 1.09× | 1.62× / 1.60× | 2 → 2 | 743 → 684 |
| Parse 16 mixed IDs, eight runs | 417 → 244 | 1.69× / 1.70× | **0.54× / 0.53×** | 12 → 5 | 6,146 → 4,054 |
| Parse 256 five- to nine-byte IDs | 663 → 157 | 4.19× / 4.15× | 7.53× / 7.48× | 2 → 2 | 5,272 → 1,935 |
| Read all 256 five- to nine-byte IDs | 2,028 → 1,530 | 1.33× / 1.33× | **0.79× / 0.78×** | 4 → 4 | 30,156 → 26,819 |

**Six of 47 cases reached median 3× Prost** on both CPU and elapsed
time in both captures. They were `parsesingle256`, `large256`,
`negative256`, `parse256`, `readones256` and `readparse256`.
**27 of 47 fell below parity** on at least one clock in both captures.
The [score report](score.py) prints the case names and all ratios.

No case exceeded the 1% regression limit against the previous pbrs
on either timing median. Instruction counts, requests and requested
bytes never increased. Eighteen split or mixed cases made fewer
allocation requests. The eight-run 16-ID parse requested 424 bytes,
down from 1,152. Prost requested 224 bytes in three calls.

The [baseline](main.svg) and [combined](combined.svg) profiles include
setup and warmup. Inside the measured 4,096-iteration parse of 256
mixed IDs, `validate_bulk_16` went from 10,723,328 to 4,276,224
inclusive instructions. The per-operation table uses separate
Callgrind windows at 500 and 1,000 iterations.

### Limits

These are batch measurements on one shared Linux x86-64 host. Even
the two linked Prost builds differed by over 2% in 32 of 47 cases in
the first run and 29 in the repeat. For example, the cached pbrs getter
kept the same 484 instructions while timings shifted by over 50%.
The validator does no work on that getter. Treat small timing changes
cautiously. No per-call latency tails, hardware counters, Arm timings,
RPC throughput or direct Google kernel comparisons were measured here.

## Why combine the changes?

[The earlier helper alone](../packed-varint-merge-20261212/README.md#generated-ids)
saved seven requests on eight runs but lost 29 of 32 CPU pairs on
`parsesingle256`. Its [profile](helper.svg) had the same count of
validator instructions as the baseline.

A [separate consumer](probe.rs) timed validation, copying the message,
copying the payload, generated parsing and Prost separately. It placed
the 940-byte payload at offsets 0, 3, 15, 31 and 63 modulo 64.
It used the same 256 values with their 64 negatives interleaved,
rotated, grouped or shuffled. Each capture has 12 randomized blocks.
At offset 3 on CPU 4, the original interleaved baseline took 309 ns to
validate and 32 ns to copy the complete message. Grouping the negative
values reduced validation to 89 ns. These independent timings cannot
be added to predict total parse time. The helper's earlier loss did
not reproduce consistently across offsets and linked executables.
Input alignment alone does not explain it. See [CPU 4](components.csv.gz)
and [CPU 2](repeat.csv.gz).

The [wider validator alone](wide.patch) cut `parsesingle256` from
3,404 to 1,764 instructions, but `parsesingle16` rose from 743 to
754, a 1.48% increase. Its [profile](wide.svg) and [measurements](wide/)
remain available. The combined path reduced both counts and cleared
the original [1% guard](../../plan/world-class/README.md#scoreboard).

## Compatibility

The public test covers two long values in one window and two more
at window boundaries. Both `parse` and `parse_bytes` reject a truncated
payload even when the following tag would finish the value. The
scalar differential test checks 176 starting offsets, six possible
tenth bytes and ten lengths.

The [Prost 0.14.4 decoder](https://docs.rs/prost/0.14.4/src/prost/encoding/varint.rs.html#136-147)
and [protobuf-go v1.36.10](https://github.com/protocolbuffers/protobuf-go/blob/v1.36.10/encoding/protowire/wire.go#L341-L351)
also check the last byte for overflow. The [standalone Rust consumer](peer.sh)
runs the guide example and compares pbrs with Prost. Both read the
same 83 values and rejected overflow at all four offsets. The Go
comparison is source-only.
The [compiler fixture](google.py) ran against C++ protoc 35.1. It
re-encoded the valid 83 values identically and rejected a truncated
field and a tenth continuation bit. Replacing the final 1 of a
negative value with 2 at any of four offsets produced `i64::MAX` in
protoc. The [Rust test](../../../tests/runtime.rs) requires both
pbrs parsers to reject this out-of-range input before the first read.

```sh
cargo test --locked -p pbrs --lib varint_validation
cargo test --locked -p pbrs --test runtime packed_varint
cargo test --locked -p pbrs --test repeated_storage split_varint_runs
python3 -B docs/evidence/packed-validate-20261212/google.py
bash docs/evidence/packed-validate-20261212/peer.sh  # needs cached Cargo dependencies
```

The [Google v35.1 conformance record](conformance.json) is for the
clean source commit `0c9f4b3`. Two required runs and one recommended
run each passed 5,631 cases and 909 text cases with zero failures or
skips. The runner covers through Edition 2023. Shared generated
consumers passed 248 tests across 19 upstream suites and one local
suite, plus six shim tests. The shared suite retains five documented
exclusions. Full release qualification remains separate.

Recheck the code and generated consumers from a checkout with the
[pinned compiler and runner](../../../scripts/conformance.sh) available.

```sh
bash scripts/regen-generated.sh --check
cargo test --locked -p pbrs --lib --test codegen_compat --test differential_binary --test google_shared --test runtime --test repeated_storage
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo clippy --locked -p pbrs --lib --test repeated_storage -- -D warnings
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
```

## Replay

With Bash and Python 3.11 or newer, read the [24 cases](combined/segments/)
and [23 controls](combined/controls/) without building anything.

```sh
d=docs/evidence/packed-validate-20261212
python3 -B "$d/score.py" "$d/combined"
report=$(mktemp)
bash "$d/replay.sh" > "$report"
grep -E '^(parsesingle256|readsingle256|parseeight16) ' "$report"
```

For a new measurement use a full checkout and an unused output
directory. Choose two available CPUs. Select `combined` for the new
parser, `wide` for the validator by itself or `probe` for the offset
experiment. Each command builds only the requested pair.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" combined "$work/combined"
```

- AMD EPYC 9V74, Rust 1.100.0, glibc 2.41, protoc 35.1, GNU patch,
  binutils and Valgrind 3.24. The [locked consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
  uses thin LTO and one codegen unit.
- Each main comparison uses 16 shuffled blocks per CPU, alternating
  revision and peer order. The CPU 2 repeat quadruples iterations in
  each block. Allocation instrumentation runs separately. Each CSV
  has adjacent JSON with executable hashes and cgroup counters. No
  throttling was recorded in the four combined captures.
- We reused the baseline executables from `1359426`. The only Rust
  source change through `dd865c8` was in a test-only module. Compare
  the hashes in [PK-04l](../packed-varint-merge-20261212/helper/segments/paired.json)
  and [PK-04n](combined/segments/paired.json). The replay script builds
  the baseline from `dd865c8` and reconstructs held experiments in a
  temporary Git index. The combined tree is `501e50a2f2a77870177723eb8d4a03a3643aab34`.

## Next experiment

Profile `readlarge256` after validation. Measure the first materialization
and sum separately from a cached sum. Keep the same width distribution,
negative IDs and non-minimal valid encodings. A useful decoder change
should also hold up on `readsingle256`, `readnegative1` and split runs.
Compare against the faster linked Prost in both executables, keep the
1% guard and repeat on Arm before drawing cross-platform conclusions.
