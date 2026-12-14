# Writing packed int32 IDs into a fresh buffer

**PK-04as, local dev-loop comparison.** When all 16 IDs fit in one
byte, the first `serialize()` of a populated message now makes **three
allocation requests instead of four**. The writer builds the ID
payload in one allocation. It still needs the decoded IDs and output
vector. Rebuild with the [updated runtime](https://github.com/mingley/pure-protobuf/commit/39a87f2bd913f6837c873e163a55cfff03479294)
to use it with existing generated bindings.

From the repository root, inspect the captured data without compiling.
For a handler that accepts a shared frame and serializes a response
once, start with `sharefullforward16`. `sharefullfirst16` times the first
write **after** parsing. Use `fullforward16` for a borrowed slice.

```sh
study=docs/evidence/packed-int32-write-20261214
python3 -B "$study/int32.py" stages
python3 -B "$study/int32.py" report sharefullforward16
python3 -B "$study/int32.py" report sharefullfirst16
python3 -B "$study/int32.py" report --all
python3 -B "$study/int32.py" recheck
python3 -B "$study/int32.py" original recheck
python3 -B "$study/boundaries.py" report --work
```

## Which operations got faster?

The table gives CPU time on the [base](https://github.com/mingley/pure-protobuf/commit/6ae62ab53f0ba2fb572f9e7149666564a2ae96e8)
or Prost 0.14.4 divided by CPU time on the new pbrs build. Larger
than one favors the new build. Each pair shows logical CPUs 4 and 2.
A full message includes strings, a map, a nested message and a byte
payload. Rows marked IDs only use the same generated type with just
the packed field present.

| Operation on shared input | Base / new | Prost / new |
| --- | --- | --- |
| Full message, 16 IDs, first write after parsing | 1.064 / 1.044 | 0.952 / 0.853 |
| Same, second write of each message | 0.968 / 1.031 | 2.597 / 2.238 |
| Same, parse and forward | 1.005 / 1.035 | 1.263 / 1.288 |
| Same, parse and forward with both payloads shared | 1.030 / 1.039 | 1.258 / 1.243 |
| Same, parse, read IDs, append 99 and write | 1.072 / 1.090 | 1.104 / 1.135 |
| IDs only, 128 copies of 127, first write | 1.372 / 1.333 | 1.532 / 1.408 |
| IDs only, 128 copies of 127, parse and forward | 1.438 / 1.387 | 3.075 / 3.030 |
| IDs only, 1 through 128, parse and forward | 1.317 / 1.320 | 2.672 / 2.640 |
| IDs only, 128 copies of 300, parse and forward | 1.002 / 0.988 | 2.697 / 2.612 |
| IDs only, 128 mixed values, parse and forward | 0.984 / 0.991 | 1.102 / 1.102 |
| IDs only, 512 copies of 127, parse and forward | 1.583 / 1.594 | 6.166 / 6.194 |

**5 of 77 reached 3× Prost throughout, down from 6.** Another 31
trailed on both clocks and CPUs, down from 32. Forwarding 128
one-byte IDs crossed 3×. Repeated writes on the same prepared
message crossed in one configuration and fell below in three
others. Those repeated writes had unchanged allocation and instruction
counts and are sensitive to how the executable is linked. The other
3× cases were forwarding 512 one-byte IDs and repeated writes with
negative or mixed IDs. These are selected generated codec cases on
one host. No gRPC, direct kernel or reflection performance follows.

**Tails differ by operation.** For `sharefullfirst16`, p50/p99 changed
from 150/982 to 130/1,001 ns on CPU 4 and from 150/1,041 to 131/1,091 ns
on CPU 2. First-write p99 got worse on both. For `sharefullforward16`,
p50/p99 went from 470/641 to 451/621 ns and from 471/631 to 451/621 ns.
Timer cost was 20/31 ns on both CPUs. No throttling events were
recorded. In the [original forwarding control](original/recheck.json.gz),
both executables on both CPUs used about 3–5% less CPU time on shared
input. The [expanded comparison](recheck.json.gz) also kept this win.

**25 of 77 cases saved at least 2% in instructions.** In the
[first write before](old/sharefullfirst16.svg) and
[after](new/sharefullfirst16.svg), the `VarintI32` encoder went from
about 651 to 439 instructions per operation, including callees.
The full operation fell from 2,246 to 2,034 and requested 153 bytes
instead of 161. Prost requested 73 bytes in one call on the shared
input. The [parse and forward profiles](old/sharefullforward16.svg)
show 6,253 instructions before and [6,038 after](new/sharefullforward16.svg).
The largest increase on the 77 cases was 0.87% for the first write
of eight short IDs. No case exceeded the 1% work limit, including
the four original and 20 additional boundary controls.


## What changed in the writer?

The [previous profile](../packed-forwarding-20261214/README.md#next-experiment)
identified two vectors on the first write. One contains the decoded
IDs, the other their normalized encoding. This change targets growth
of the second vector. A new byte buffer took eight bytes on the first
push and grew to 16 at the ninth. The [regression test](../../../tests/repeated_storage.rs)
observed two requests totaling 24 bytes for nine IDs before the fix.

For a fresh buffer and more than eight values, the
[encoder](../../../src/packed.rs) checks the first eight together.
If they fit, it writes the leading run of values from 0 through 127
with one exact-size iterator. When a wider ID follows, it reserves
the next power of two first. This avoids growing a nine-byte prefix
to 18 when a scalar loop could have fit the whole result in 16.
The growth comparison describes the tested Rust versions. The bytes
on the wire are independent of the allocator.

The ordinary encoder handles the remaining IDs, including negative
values that take ten bytes. Buffers with existing capacity keep their
usual append behavior. The parser, field representation, generated
code and custom codec contract are unchanged. There is no new
`unsafe` code or dependency.

**Why decode at all?** A valid 64-bit varint can change when narrowed
to 32 bits. The accepted payload `87 80 80 80 10` represents 2³² + 7
and must serialize as `07` for an `int32` field. The current codec's
wide-varint shortcut assumes that every encoded value survives the
round trip. Using it here would be incorrect. This change operates
on validated, decoded values. Skipping decoding for an untouched
one-byte run remains open.

## What failed during development?

Two trials exceeded the [1% limit on additional work](../../../bench/devloop/src/main.rs).
Use `git apply --unidiff-zero` on `6ae62ab` in a scratch checkout
to inspect either trial. Neither patch ships.

- [Checking the whole list first](first.patch) saved an allocation
  when every value fit. A final two-byte ID forced a second walk
  over the same values. It cost [9.52% more instructions](first.json.gz)
  to forward 128 IDs with that ending.
- [Writing just the short prefix](second.patch) fixed the long-prefix
  case. The [128 two-byte IDs](second.json.gz) then took 1.67% more
  instructions. A [wider ninth ID](second-edges.json.gz) raised the
  cost of the first write by 1.99%.

Recheck a rejected trial with the same guard. The last command should
identify four regressions and exit unsuccessfully.

```sh
study=docs/evidence/packed-int32-write-20261214
trial=$(mktemp -d)
mkdir "$trial/old" "$trial/new"
cp "$study/old/work.json.gz" "$trial/old/"
cp "$study/first.json.gz" "$trial/new/work.json.gz"
python3 -B "$study/int32.py" report --work --results "$trial"
```

## Next experiment

**Investigate the first write of negative IDs.** On the full shared
message with 16 copies of −1, the new build requested 640 bytes over
nine calls compared with one call for 218 bytes on Prost. Prost CPU
time divided by pbrs CPU time was 0.464 / 0.396. The pbrs first-write
p99 reached 1,923 / 1,913 ns. CPU ratios between pbrs revisions
changed substantially across repeats, so the reliable signal here
is the extra work relative to Prost. The mixed-width first write also
trailed at 0.562 / 0.521.

Run `python3 -B docs/evidence/packed-int32-write-20261214/int32.py report sharenegativefullfirst16`.
Profile the decoded ID vector and the encoded byte buffer separately.
Test a checked reservation for a long leading run of negative values
in a fresh buffer. Compare with the existing signed 64-bit reservation,
including lengths around the first growth, a nonempty output, mixed
widths, negatives at the end and edit-then-write. Keep validation,
canonical output and both earlier forwarding controls. Check per-call
p99 as well as total CPU. An isolated first sum of 16 IDs remains
unmeasured.

## Rebuild the generated consumers

Start at the repository root with full history and an empty scratch
directory. On Linux, use GNU sed, Rust 1.100.0, protoc 35.1, Python
3.12 and Valgrind 3.24. Choose two allowed logical CPUs. This run
used CPUs 4 and 2 on one AMD EPYC 9V74.

```sh
set -eu
study="$PWD/docs/evidence/packed-int32-write-20261214"
out=$(mktemp -d)
(
    cd "$out"
    bash "$study/build.sh" old
    bash "$study/profile.sh" old
    bash "$study/build.sh" new 39a87f2bd913f6837c873e163a55cfff03479294
    bash "$study/profile.sh" new
    for rev in old new; do
        mkdir -p "boundaries/$rev"
        (
            cd "boundaries/$rev"
            for exe in field.time field.alloc mirror; do
                ln -s "../../$rev/$exe" "$exe"
            done
            python3 -B "$study/boundaries.py" collect --profile
        )
    done
    python3 -B "$study/boundaries.py" report --results boundaries --work
    (
        cd original
        python3 -B "$study/int32.py" original report --results . --work
        python3 -B "$study/int32.py" original collect --cpus 4 2
        python3 -B "$study/int32.py" original recheck --cpus 4 2
    )
    python3 -B "$study/int32.py" report --results . --work
    python3 -B "$study/int32.py" collect --cpus 4 2
    python3 -B "$study/int32.py" recheck --cpus 4 2
    python3 -B "$study/int32.py" report --results . sharefullfirst16
)
```

The [builder](build.sh) keeps the schema, Cargo lock, compiler and
two named executables fixed. It builds the [original consumer](../packed-byte-sibling-20261214/consumer.rs)
and the [separate write loops](../packed-forwarding-20261214/writes.rs.inc)
on `6ae62ab` and then replaces only `src/packed.rs`. The Rust
[benchmark crate](../../../tests/proof/codec_benchmark/Cargo.toml)
uses thin LTO and one codegen unit. Each executable checks canonical
output, edits, clones and input lifetime outside the timer.

The [case list](int32.py) adds [integer patterns](values.rs.inc) to
the [40 operations](../packed-forwarding-20261214/README.md#what-ran-inside-the-timer).
`short` fills the list with 127, `wide` with 300 and `negative` with
−1. `mixed` cycles through 0, 128, −1, the largest signed 32-bit value
and 7. `late` changes just the last ID to 128. The
[boundary checks](boundaries.py) count instructions and allocations
around 8, 16 and 32 values with a two-byte ID at the end.

Each of the [first](paired.json.gz) and [longer](long.json.gz) runs
contains 16 randomized paired blocks. The second CPU uses four times
the batch length. Each p50 and p99 uses 1,024 individual measurements
with timer overhead. Ratios use the median of paired ratios and the
faster linked Prost control in each block. The [recheck](recheck.json.gz)
and [original comparison](original/recheck.json.gz) repeat the CPU and
elapsed batches on separately linked consumers in ten blocks per CPU.
The [work counts before](old/work.json.gz) and [after](new/work.json.gz)
use Callgrind slopes between 500 and 1,000 operations and a separate
allocation build. Requests include reallocations. Requested bytes
measure neither peak memory nor retained input.

## Check wire compatibility

The [oracle](peers.py) uses Python protobuf 7.35.1 with upb and checks
84 examples with the protoc 35.1 C++ command line. The [Rust test](peers.rs)
compares both borrowed and shared parsing against 700 reference rows,
including 17 truncated payloads. It checks unedited output, append on
a clone and serialization of the unchanged original. These examples
include split runs and values that truncate to 32 bits or normalize to
one byte. Run from a clean scratch checkout with the pinned tools.

```sh
set -eu
study=docs/evidence/packed-int32-write-20261214
export PBRS_PACKED_ORACLE=$(mktemp)
test ! -e tests/packed_int32_peers.rs
cp "$study/peers.rs" tests/packed_int32_peers.rs
trap 'rm tests/packed_int32_peers.rs "$PBRS_PACKED_ORACLE"' EXIT
python3 -B "$study/peers.py" > "$PBRS_PACKED_ORACLE"
cargo test --locked -p pbrs --test packed_int32_peers
```

## Runtime checks

Run from the repository root with the [pinned Google tools](../../../vendor/google/PIN).

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p pbrs --no-deps
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
```

On `39a87f2`, all 13 bundled bindings matched. The [Google conformance results](conformance.json) record 5,631 binary
and JSON cases plus 909 text cases per run, with no failures or skips
in any of the three passes. The pinned runner covers through Edition
2023. It cannot establish [Edition 2024 qualification](../../edition-2024.md).

The shared Rust runner passed 248 tests in 19 upstream suites and
one local suite with seven documented exclusions. The focused checks
passed 389 tests on Rust 1.100.0 and 340 on 1.85.0. All 21 storage tests
without default features and all 13 code generation compatibility
tests passed, including the isolated offline consumer. The embedded
target was compile-checked only. No Miri, fuzzing, full release
qualification or human guide testing ran in this experiment.
