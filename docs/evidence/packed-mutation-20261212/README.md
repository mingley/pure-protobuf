# Editing packed numbers in generated Rust messages

[Edit a value](../../guides/codegen.md#edit-a-repeated-number-in-place) ·
[Replace a field](../../guides/codegen.md#copy-a-repeated-field) ·
[Repeat this comparison](#reproduce)

When you need to change one number, use `ids_mut().set(index, value)`.
In a [three-CPU repeat](recheck.json), changing one element of a 64-ID
field took 5.59 ns of process CPU, down from 6.70 ns. All 24 pairs
improved. Replacing all 64 IDs was essentially flat. **Prost still
leads on both operations.** These local dev-loop measurements cover the
default generated Rust bindings. They do not measure gRPC or the
Google-generated kernel.

## What changed

PK-32d · A13 and A15 · December 12, 2026. On
[`63e2a52`](https://github.com/mingley/pure-protobuf/tree/63e2a525340a061aa1fd4f2c27e0818386b15efb),
even an already decoded field paid the setup cost of a function that could
decode a lazy wire value. We tested whether moving that work out of the
common path would reduce instructions for a single edit at 64 IDs and
replacement of an existing 64- or 256-ID vector.

[`d35d19a`](https://github.com/mingley/pure-protobuf/commit/d35d19a88adf4ea8cfc383085cea86d357633e47)
still invalidates the encoded output on every mutable access. It calls
a separate helper only when wire bytes remain or the vector is missing.
The latter can happen after a custom decoder fails while appending.
A fresh field still allocates 104 bytes of packed state in this build.
The field layout and public API are unchanged.

For 5,000 warm 64-ID replacements, `Packed::force_vec` fell from
192,503 to 157,055 Callgrind instructions including setup and warmups.
The corresponding totals under `main` were 870,621 and 835,176.
The copy routine accounted for 384,864 instructions in both.
The executable's text size increased by 596 bytes.
[Before profile](base.svg) · [After profile](candidate.svg)

Two earlier trials missed the limits. Checking for a cached encoding
before doing any preparation left 305 instructions on the 256-ID
replacement, down only 1.29% from 309. Moving all invalidation into
a separate function cleared that target but raised the one-ID edit plus
serialization from 686 to 699 instructions. We kept invalidation inline.

## Results and limits

The [before capture](before.json) and [three-way comparison](samples.json)
use the same generated [Ids and Tags](../../../proto/codec_cases.proto)
and locked [Prost 0.14.4 consumer](../../../tests/proof/codec_benchmark/Cargo.toml).
The [new operations](mutation.rs) start with a populated destination
whose serialization has already been checked. `edit` toggles ID zero
between 0 and 1. `emit` also encodes after every edit. `cached` replaces
all values from a parsed, already read source and encodes each result.
These last two cases include serialization cost. `reuse` replaces all
values without encoding inside the loop. `copy` creates a new destination.
[Definitions of the other controls](../repeated-copy-20261212/README.md#what-the-comparison-measures)

Each group of three numbers gives **before / after / Prost**. CPU times
are medians over all six peer orders with a separate process for each
entry. Ir is the difference in Callgrind counts between 1,024 and 2,048
operations divided by 1,024. The two allocation columns give **after /
Prost** per operation, counting reallocations at the full requested size.
Both allocation counts and requested bytes matched the original pbrs
build on all 46 cases.

| Operation | Elements | CPU ns | Ir | Requests | Bytes requested |
| --- | ---: | ---: | ---: | ---: | ---: |
| edit | 64 | 6.70 / 5.44 / 1.10 | 78.0 / 71.0 / 11.0 | 0 / 0 | 0 / 0 |
| reuse | 64 | 10.97 / 11.55 / 7.06 | 165.0 / 158.0 / 99.0 | 0 / 0 | 0 / 0 |
| reuse | 256 | 22.78 / 22.31 / 22.09 | 309.0 / 302.0 / 243.0 | 0 / 0 | 0 / 0 |
| copy | 0 | 29.87 / 29.60 / 12.01 | 245.0 / 239.0 / 46.0 | 1 / 0 | 104 / 0 |
| copy | 64 | 39.24 / 38.77 / 25.41 | 535.0 / 529.0 / 320.0 | 2 / 1 | 616 / 512 |
| emit | 1 | 52.28 / 48.68 / 23.54 | 686.0 / 679.0 / 250.0 | 2 / 1 | 11 / 3 |
| emit | 64 | 290.23 / 286.81 / 269.33 | 5048.0 / 5041.0 / 5005.0 | 7 / 1 | 760 / 256 |
| cached | 64 | 297.60 / 295.26 / 280.33 | 5141.0 / 5134.0 / 5096.0 | 7 / 1 | 760 / 256 |
| cached | 256 | 933.37 / 935.94 / 1159.75 | 15997.0 / 15990.0 / 20990.0 | 10 / 1 | 5197 / 1109 |
| roundtrip | 0 | 102.61 / 100.68 / 34.00 | 1371.1 / 1379.1 / 549.0 | 3 / 1 | 168 / 32 |
| roundtrip | 64 | 451.50 / 452.60 / 347.40 | 7284.5 / 7292.5 / 6123.0 | 11 / 3 | 1440 / 800 |
| append | 64 | 41.94 / 40.96 / 26.68 | 571.0 / 565.0 / 365.0 | 2 / 1 | 616 / 512 |
| tags | 64 | 613.69 / 622.26 / 1502.98 | 5940.0 / 5940.0 / 23924.0 | 2 / 65 | 3096 / 1910 |

The 64-ID edit used 8.97% fewer instructions. Replacing 64 or 256 IDs
used 4.24% and 2.27% fewer respectively. No cell exceeded the 1% regression
limit for instructions, allocation calls or bytes. Parsing, replacing
and serializing added eight instructions at both sizes. Revert if a
repeat misses the 2% gain on any target, exceeds the regression limit
or fails a correctness gate.

CPU results vary more. The short 64-ID replacement took longer. It improved
in five of eight [longer pairs](repeat.json) and only 11 of 24 pairs on
three CPUs (10.76 to 10.79 ns). Replacing 256 IDs improved in 18 of 24
pairs (22.89 to 22.03 ns). A fresh empty copy still lost 15 of 24 and
the 64-ID round trip lost 15 of 24, with medians of 450.08 and 450.02 ns
for the latter. [Replay these controls](recheck.py)

We [rechecked three slower controls](controls.json). With an empty
replacement, the round trip was slower in seven of eight initial pairs
but faster in 13 of 24 additional pairs, with medians of 101.33 and
101.64 ns. A fresh 64-ID copy improved in 19 of 24 additional pairs.
Copying 64 tags improved in only 10 of 24, with unchanged instructions
and medians of 625.59 and 625.68 ns. The append control was faster
in 12 of 24 pairs and its median rose from 41.34 to 41.57 ns.

### Where the seven requests come from

At 64 IDs both edit-and-encode and replace-and-encode requested 760 bytes
across seven allocations. Prost requested 256 in one. The
[allocation trace](allocations.py) compares 2,048 and 1,024 operations on
the timing binary and reconciles the difference against the independent
allocation counter. Both operations gave the same breakdown.

| IDs | Packed buffer allocations | Packed buffer reallocations | Final message allocations |
| ---: | ---: | ---: | ---: |
| 1 | 1 | 0 | 1 |
| 64 | 1 | 5 | 1 |
| 256 | 1 | 8 | 1 |

**Next experiment.** Reduce growth of the packed buffer without inflating
requested bytes for short values. Compare one-byte, mixed and negative
IDs and include a cached read without a write. This study does not
establish 3× performance, retained memory, or tail latency.

## Correctness and scope

The [generated regression](../../../tests/runtime.rs) parses an overlong
varint and serializes with and without a prior read. It checks canonical
bytes after one edit and after two consecutive edits, and verifies that
the clone keeps the original values. A
[custom codec test](../../../src/packed/wire_tests.rs) writes immediately
after a failed append, before another operation can repopulate the vector.

The [Google v35.1 report](conformance.json) covers the native pbrs test
program through Edition 2023. Both required passes and the recommended
pass each completed 5,631 binary/JSON and 909 text cases without skips
or failures. Use the same [pinned runner and command](../repeated-scalar-copy-20261212/README.md#conformance-with-a-partial-sdk).
The separate shared Rust suite passed 248 tests across 19 upstream
suites and one local suite. Five file exclusions and two scoped
exclusions remain. Neither result qualifies every official kernel API.

```sh
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test google_shared --test upb_kernel
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --doc copy_from
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
bash scripts/test-rust-out-shared.sh --offline
```

## Reproduce

Replay the stored data from the repository root with Python 3.10 or newer.

```sh
proof=$PWD/docs/evidence/packed-mutation-20261212
python3 -B "$proof/check.py" before
python3 -B "$proof/check.py" samples
python3 -B "$proof/check.py" repeat
python3 -B "$proof/recheck.py"
python3 -B "$proof/recheck.py" --controls
```

For a fresh run, use Linux with three allowed CPUs and both commits in
the checkout. The [build script](build.sh) extends the previous
[driver](../repeated-copy-20261212/copy.rs) and uses a second build
for allocation counters. Both peers run an odd count as a smoke test
to catch a stale first element. The sample run uses 64 warmups, then
100,000 operations per process (50,000 for strings and round trips).
The [repeat](../repeated-copy-20261212/repeat.py) alternates the two
pbrs versions over eight blocks. The [longer checks](recheck.py)
alternate them eight times per CPU.

Recorded on an AMD EPYC 9V74 VM with rustc 1.100.0, protoc 35.1,
Python 3.12.14 and Valgrind 3.24.0. The primary run used CPU 4.
Rebuilding both revisions in the same paths reproduced all four binary
hashes in `samples.json`. Debug information can make hashes path-dependent.

```bash
repo=$PWD
proof=$repo/docs/evidence/packed-mutation-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/check.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/check.py" samples --run
  python3 -B "$proof/check.py" repeat --run
  python3 -B "$proof/recheck.py" --run
  python3 -B "$proof/recheck.py" --controls --run
  python3 -B "$proof/allocations.py"
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs reuse 64 5000
    callgrind_annotate --inclusive=yes "$name.flame" > "$name.txt"
  done
)
```
