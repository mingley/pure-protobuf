# Where does encoding and merging an ID lose to Prost?

For an existing typed message, [merge it directly](../../guides/migration.md#how-do-i-merge-two-messages).
If you already have protobuf bytes, call `merge_from_bytes`. If you need
the encoded form too, [reuse an output vector](../scalar-encode-20261212/README.md#reuse-a-buffer-when-you-control-the-output).
Remember that `encode` appends. Clear the vector between messages.

**Keep the current writer.** Two ways of narrowing integer writes cut
instructions. Both cost more CPU when a generated consumer encoded and
merged 100 changing IDs in shuffled order. Neither patch ships. The
[regression tests](../../../tests/runtime.rs) cover the ten widths, cache
invalidation after each write, omitted zeros and exact-size buffers.

## Which operation trails Prost?

PK-19c · Local dev-loop measurements at `f12856d` on an AMD EPYC 9V74.
The ratio is Prost CPU time divided by pbrs CPU time. Higher is better
for pbrs. The range spans six observations using the same baseline
binaries across two experiments, two CPUs and two link layouts. The
3× target remains open for every row.

| Baseline operation | Prost / pbrs CPU |
| --- | ---: |
| Encode a fixed ID into a reused vector, all ten widths | 0.48–0.86× |
| Encode the four-byte ID 123456789 | 0.50–0.52× |
| Merge that ID from existing bytes | 1.00–1.05× |
| Encode and merge that ID | 0.85–0.88× |
| Encode shuffled IDs | 1.16–1.21× |
| Encode and merge shuffled IDs | 0.81–0.83× |

The [previous narrow lead on merging bytes](../varint-merge-20261213/README.md)
reached a near tie in this build. One median was 0.9997×. Neither
implementation allocated in these operations. The loops observe the
encoded slice or the merged message, so adding the individual operation
times does not predict the combined cost.

## Why were the changes held?

Both patches narrow the seven-bit groups to `u32` when at most four
bytes are needed. [Narrow first](narrow.patch) checks the four-byte
limit before the three-byte limit. [Keep order](ordered.patch) keeps
the original comparisons and narrows inside each branch. Both retain
the single-slice write and the one- and two-byte inline paths.

| Instructions per operation | Baseline | Narrow first | Keep order |
| --- | ---: | ---: | ---: |
| Encode three bytes | 97 | 91 | 86 |
| Encode four bytes | 97 | 89 | 88 |
| Encode and merge four bytes | 229 | 221 | 220 |
| Encode and merge shuffled IDs | 258.3 | 256.3 | 256.3 |

In the four-byte profile the medium-width encoder went from
[39 instructions](base.svg) to [31](trial.svg) and [30](ordered/trial.svg).
Executable text grew by 24 and 40 bytes respectively. Both trials passed
the instruction and allocation gates for all 35 cases
([narrow first](devloop.txt), [keep order](ordered/devloop.txt)). The first also
passed the separate 94-case check. The second stopped after the timing
regression.

The table shows baseline CPU divided by trial CPU. Below 1 means the
change slowed the workload. The second link shuffles function placement.

| Workload | Patch | CPU 4 | CPU 2, longer | CPU 4, second link |
| --- | --- | ---: | ---: | ---: |
| Encode four bytes | Narrow first | 1.028 | 1.031 | 1.046 |
| Encode four bytes | Keep order | 1.050 | 1.036 | 1.068 |
| Encode and merge four bytes | Narrow first | 1.025 | 1.032 | 0.987 |
| Encode and merge four bytes | Keep order | 1.061 | 1.040 | 0.967 |
| Encode and merge shuffled IDs | Narrow first | 0.981 | 0.981 | 0.989 |
| Encode and merge shuffled IDs | Keep order | 0.974 | 0.968 | 0.973 |

The shuffled merge cost **1.1–2.0% more CPU** for the first patch and
**2.7–3.3% more** for the second. The empty `Scalars` control varied with
code placement. Its two second-link ratios were 0.834 and 1.086 even
though it never enters the integer writer. Both builds used 50
instructions and zero allocations for that control. The unchanged
Prost empty control also shifted by about 20% on the first relink.

Each latency capture contains 16,384 individual samples per case.
Shuffled merge p50 stayed at 30 ns. Baseline p99 was 50–51 ns and
trial p99 was 50–60 ns. The empty timer measured 20 and 31 ns.
These samples have too little resolution to attribute small changes.

**Next experiment.** Hold the byte sequence fixed and compare two
ways to feed the merger. Read one freshly encoded slice immediately,
then repeat with an equivalent prebuilt slice. Keep the same shuffled
order and indexing, repeat with independent seeds and compare both
links. The changing-width result comes from one deterministic order.
Keep any change that repeatedly slows that workload out of the runtime.

## What the tests measure

The [generated consumer](encode.rs) uses the same
[codec schema](../../../proto/codec_cases.proto) for pbrs and Prost 0.14.4.
Both start from generated messages and can reuse enough vector capacity
for the full output. The measurements cover native bindings only. The C/C++ kernels,
Google-generated Rust bindings and gRPC have separate benchmarks.

| Case | Work inside the measurement |
| --- | --- |
| `encode1` through `encode10` | Clear a vector, encode one existing ID, expose the bytes to the caller. The number counts value bytes, excluding the tag. |
| `reuse1` | Clear, encode ID 123456789, then merge those bytes into an existing ID. |
| `wire1` | Merge the same pre-encoded bytes. |
| `vary0` and `vary1` | Cycle through 100 shuffled, prebuilt messages covering all ten widths. Encode alone or encode and merge, respectively. |
| `reuse0` | Encode default `Scalars`, then merge the empty slice into a populated destination. |

The mixed inputs include indexing. They exclude setting fields. The
[packed and owned controls](../varint-writes-20261212/README.md#results-by-width)
measure setters and owned outputs separately. In the rotating merge
check, each executable also stops after each possible prefix of the
100-message cycle. The consumer checks the final encoded bytes and ID,
including pbrs serialized size. All values are nonzero, so the most
recent occurrence determines the result.

## Reproduce the comparison

From the repository root, this command checks the archived measurements
with Python 3.12. It does not compile anything.

```sh
bash docs/evidence/reused-id-20261213/replay.sh
```

[Rebuild the trial trees](trials.sh) from the pinned parent using a
local scratch clone. Both patches include the exact-sink test. The
measurement harness is identical across all three versions. The only
library file that differs is `src/wire.rs`.

| Snapshot | Git object |
| --- | --- |
| [Baseline](base.json) | Commit `f12856d45376b6e1ac79e25a8bb8e6f2b8a1d00e` |
| [Narrow first](trial.json) | Tree `94f3bf19ac23b032223f065a90c0e0c725dd6524` |
| [Keep order](ordered/trial.json) | Tree `a3efc12b67f8cc6adccca892b26396da89fbe473` |
| [Tests on the unchanged writer](conformance.json) | Commit `1be948db74d66da64ead4d0bd601e3e03d7ae532` |

The final test revision checks all ten widths and omitted defaults via
generated `Int64Value` messages. The sink check varies every possible
seven-bit digit with nonzero neighbors and verifies the encoded bytes,
number of slice writes and guard bytes. Google v35.1 conformance covers
5,631 binary/JSON and 909 text cases per pass up to Edition 2023. Both
required runs and the recommended run passed with zero failures.

For a fresh capture use a Linux x86-64 machine with Rust 1.100.0, its
default LLD linker, protoc 35.1, Valgrind 3.24, GNU binutils and
the baseline commit available in Git. Set `REPEAT_CPU` to an allowed
core other than the highest one.

```sh
here=docs/evidence/reused-id-20261213
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash "$here/replay.sh" "$work/capture"
```

The [driver](build.sh) builds all three versions in one path with thin LTO
and one codegen unit. [Capture](capture.sh) runs 16 shuffled blocks on
CPU 4, then four times as many iterations per block on CPU 2. A separate
link shuffles text sections with seed 73 and repeats the shorter run on
CPU 4. Each [report](check.py) compares against the faster linked Prost
control per block. The pbrs comparison divides baseline time by trial
time. For each set of pairs the report takes the median ratio.

[Baseline](base.json) and [trial](trial.json) count instructions per call
using the difference between 1,000 and 500 iterations under Callgrind.
A separate allocator build records calls and bytes. The [additional
controls](samples.json) use the [existing 94-case driver](../varint-writes-20261212/writes.py)
and its [baseline](before.json). Use its instruction and allocation
measurements for regression checks. Its timing overlapped correctness
tests on separate CPUs. This experiment did not measure syscalls, locks
or copies.

To run the stock comparator against the saved measurements, then test
the implementation with the pinned v35.1 checkout and compiler, use
these commands.

```sh
here=docs/evidence/reused-id-20261213
out=$(mktemp -d)
python3 -B "$here/check.py" --export "$out/reports"
for dir in "$out/reports" "$out/reports/ordered"; do
  cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
    compare --baseline "$dir/base.json" --current "$dir/trial.json"
done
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
