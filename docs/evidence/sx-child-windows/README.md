# Reading scalar children without an extra input view

**PK-33o · local dev-loop · December 16, 2026.** Regenerating bindings
reduced median time to parse shared SX `Nested` and read every field
by **9.46%** in two rounds of 12 paired runs. In the first round it
used less CPU in 12/12 pairs, in the second in 10/12. Prost still led
on this operation. The [standard SX comparison](#standard-sx-results)
uses a slice and drops the result without reading fields.

## What changed

With [the original generator](https://github.com/mingley/pure-protobuf/tree/02bdb9dc225729ac5deb47cb9ce645f902c709a7),
each eager `Leaf` acquired and released a shared view of the parent's
input. Its parser only reads numbers and booleans from a slice and copies
unknown fields. [The revised generator](https://github.com/mingley/pure-protobuf/commit/0a6dabd0d83ee60ab9e96b561a4b95dc9f20223f)
passes an empty optional owner to that same parser. This applies to direct
fields with same-file children containing only singular packable fields.
The parent field itself may be repeated. Lazy messages, externally
mapped types, groups, extensions and children that can retain bytes
keep their previous behavior. No runtime or public type change is needed.

On `Nested`, the `Branch` to `Leaf` calls to `Wire::window` took 580
instructions per message, now zero. Outer calls still take 580.
On `Large`, `Record` holds its leaf in a separate, lazily allocated
part of the record. It still spends 58,000 instructions on those views.
Compare the [Nested baseline](nested-base.svg) and [revision](nested-trial.svg)
or the [Large baseline](large-base.svg) and [revision](large-trial.svg).
The [before](base-windows.jsonl) and [after](trial-windows.jsonl) traces
give shape, iterations, total instructions, then window costs attributed
to Nested, Branch, Large and Record across eight operations.

## Generated API results

The table shows the median of six runs per driver on a shared CPU host.
Both libraries generate code from the same schema. Times are ns per
operation with p50 and p99 in each cell. Compare ratios within pairs.

| Nested operation | Prior pbrs | Revised pbrs | Prost 0.14.6 | Change in pbrs instructions |
| --- | ---: | ---: | ---: | ---: |
| Slice parse and drop | 636 / 846 | 621 / 792 | 616 / 786 | −2.16% |
| Slice parse and read | 681 / 1,072 | 666 / 756 | 636 / 736 | −1.99% |
| Shared parse and drop | 911 / 1,132 | 821 / 1,072 | 631 / 761 | −9.05% |
| Shared parse and read | 951 / 1,187 | 862 / 1,447 | 691 / 1,327 | −8.43% |
| Shared parse and forward | 1,172 / 1,682 | 1,071 / 1,622 | 1,001 / 1,142 | −6.58% |
| Shared parse, edit and write | 1,222 / 1,301 | 1,132 / 1,202 | 1,062 / 1,166 | −6.13% |

The shared-read p99 increase did not repeat. The two [paired](repeat.jsonl)
[rechecks](recheck/repeat.jsonl) measured median changes of −9.17% and
−8.38% at p99, and −8.31% and −6.26% for CPU. `Large` shared full reads
used identical instruction counts. Their CPU changes were −0.50% and
+5.34% and p99 varied in both directions. Treat those as inconclusive.
An [additional control](controls/repeat.jsonl) for editing a stripped-down
Large moved +0.18% at p50.

The [base](base.jsonl), [trial](trial.jsonl) and [Prost](prost.jsonl)
profiles cover 64 operations and 16 retained-size checks. The pbrs
allocation counts, requested bytes and retained bytes matched in every
comparison. Full reads of Nested still cost 15 requests and 2,104 bytes
against Prost's 13 and 664. Instructions fell in 39 cases, stayed equal in
seven and rose in 18, by at most 0.005%. Roll back if a target loses its
2% instruction gain, a control grows by over 1%, memory costs grow,
or a repeatable timing or correctness regression appears.

### Why the restriction on storage?

[The wider trial](wide/trial.jsonl) also skipped views in cold storage.
It cut shared Large full-read instructions by 2.13%, but [forwarding
from a slice](wide/controls/repeat.jsonl) took 2.24% longer at p50.
With no leaves, editing and writing took 1.85% longer. A [further
recheck](wide/recheck/repeat.jsonl) showed +1.78% and +1.05% respectively.
With the narrower generator the same recheck showed −0.78% and −1.50%.
This leaves the `Record` handoff open for a separate experiment.

## Reproduce

Start at the repository root on Linux with Rust 1.100.0, Python 3,
protoc 35.1 and Valgrind 3.24.0. Follow [the SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
to set `SX_GRPC_DIR`. These runs used an AMD EPYC 9V74 on x86-64.
The measurements used reconstructed inputs matching all five
[fixture hashes](../../../bench/sx/fixtures.sha256). Direct checkout
of SX was unavailable. Builds on other cores shared CPU quota with
the experiments. These are local diagnostics.

```sh
d=docs/evidence/sx-child-windows
python3 -B "$d/compare_windows.py"
python3 -B "$d/controls.py"
python3 -B "$d/recheck.py"
python3 -B "$d/compare_windows.py" replay "$d/wide"
python3 -B "$d/controls.py" "$d/wide"
python3 -B "$d/recheck.py" "$d/wide"
work=$(mktemp -d)
cargo fetch --locked --manifest-path bench/sx/Cargo.toml
bash "$d/consumer.sh" "$work/consumer"
bash "$d/reproduce.sh" "$work/run" 0
```

[The consumer](probe.rs) checks default, owned and boxed profiles on
shared and slice input, split messages, partial failures, required fields,
unknowns, clones, selected byte ownership and Prost round trips. The
[generator tests](../../../tests/codegen_compat.rs) cover selection
and fallbacks, including storage in a separate allocation.

[The benchmark](compare_windows.py) reuses the [generated child harness](../sx-child-storage/README.md).
Each of the six permutations of the three drivers appears once per cell
in [the timing log](times.jsonl). Repeats compare the base, another
process running that same base, and the trial in 12 shuffled blocks.
The per-driver arrays contain total CPU ns, wall p50 and p99 ns, batch
size and sample count. To reproduce the discarded variant, run the
same script with `WIDE=1` in a fresh directory.

[The baseline](base/guard.json) and [revised generator](trial/guard.json)
also ran the [18 existing codec controls](../sx-count-read/README.md)
with 100 iterations and three repeats. Use the two pinned generator
revisions above with `scripts/devloop.sh` and the same cell list.
Allocation counts matched. The largest instruction increase was
0.0782% on the 80-byte string encoder.

## Integrated checks

[Source `853f2df`](https://github.com/mingley/pure-protobuf/commit/853f2df652b9b653a7fe8ed7b6a24873a13f4882)
passed the Rust 1.85 and 1.100 parser checks, the alloc-only ARM build,
all six profile/input combinations, the ordered-map, generated parity
and old-parent controls. The [v35.1 conformance runner](conformance.json) passed the required
suite twice and the recommended suite once through Edition 2023. All
13 bundled bindings reproduced. The Google Rust shared suites reported
248 tests across 19 upstream suites and one local suite, with the seven
documented exclusions. This checks the current supported profiles.

```sh
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test depth --test typed --test fuzz_parse --test codegen_compat --test upb_kernel
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage --test depth --test typed --test fuzz_parse
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo run --locked --manifest-path tests/proof/owned_messages/Cargo.toml
python3 -B tests/proof/codegen_parity/run.py --output "$work/parity"
bash scripts/conformance.sh
bash scripts/regen-generated.sh --check
PROTOC="$PWD/target/conformance-build/protoc" bash scripts/test-rust-out-shared.sh
```

## Standard SX results

[`853f2df`](https://github.com/mingley/pure-protobuf/commit/853f2df652b9b653a7fe8ed7b6a24873a13f4882)
led Prost 0.14.6 on all ten Rust codec cases and all 60 pairs.
**17/60 pairs reached 3×.** Only Numbers decode and encode cleared
3× by median in both orders. Times are ns per operation. Ratios
divide the median Prost time by the median pbrs time.

| Operation | pbrs first · pbrs | Prost | Ratio | Prost first · pbrs | Prost | Ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small decode | 42.03 | 77.16 | **1.836×** | 42.46 | 75.87 | **1.787×** |
| Small encode | 13.57 | 23.47 | **1.730×** | 13.88 | 23.51 | **1.694×** |
| Nested decode | 612.04 | 720.70 | **1.178×** | 616.23 | 723.18 | **1.174×** |
| Nested encode | 148.15 | 349.30 | **2.358×** | 149.39 | 342.71 | **2.294×** |
| Numbers decode | 325.60 | 3,015.66 | **9.262×** | 331.93 | 3,023.28 | **9.108×** |
| Numbers encode | 53.53 | 3,926.44 | **73.350×** | 53.80 | 3,945.28 | **73.332×** |
| Strings decode | 3,064.02 | 4,753.47 | **1.551×** | 3,155.71 | 4,695.58 | **1.488×** |
| Strings encode | 536.11 | 774.63 | **1.445×** | 533.30 | 769.66 | **1.443×** |
| Large decode | 215,329.79 | 253,574.33 | **1.178×** | 222,938.20 | 246,298.03 | **1.105×** |
| Large encode | 25,606.13 | 78,675.13 | **3.073×** | 26,164.66 | 77,031.45 | **2.944×** |

SX times decoding from a slice and dropping the result. It separately
times encoding a parsed, unchanged message into a reusable buffer.
Numbers can forward packed input without decoding each element. The
[full read](#generated-api-results) and [reading packed values](../../../bench/sx/README.md#include-the-cost-of-reading-packed-values)
answer different application questions. Neither the standard codec
scores nor the child measurements establish client or server performance.

[Raw pbrs first](standard/pbrs-first.jsonl) ·
[Raw Prost first](standard/prost-first.jsonl) ·
[Driver hashes](standard/hashes.txt) ·
[SX input source hashes](standard/source-hashes.txt)

Both Rust drivers used the locked release profile, opt-level 3, fat LTO,
one codegen unit, panic abort and Rust 1.100.0. The SX driver, lockfile,
runner and generator were reconstructed from [the pinned source](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc).
The generated fixture bytes match all five expected SHA-256 hashes.
The checkout itself remains unverified. A run that overlapped CPU
throttling was stopped. Both complete orders then ran on CPU 0 with
no change in the cgroup throttle counter. The host was shared.
Keep the [full peer matrix](../../gap-audit.md#sx-benchmark-coverage)
open until the remaining implementations run on the same host.

To replay the recorded rows, run the commands below from the repository
root. To collect new rows, use the [SX recipe](../../../bench/sx/README.md#compare-the-rust-codecs)
on the pinned source, then repeat with `DRIVERS="codec-prost codec-pbrs"`
and a fresh output file. Each driver records the median of 15 batches
calibrated to approximately 100 ms. The report uses three repeats per order.

```sh
for first in pbrs prost; do
    python3 -B bench/sx/report.py "docs/evidence/sx-child-windows/standard/$first-first.jsonl"
done
```
