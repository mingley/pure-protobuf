# Parsing four repeated protobuf messages before a large field

When four small messages precede a 4 KiB payload, regenerating the
Rust bindings lowered allocation requests from **49,416 to 1,032 bytes**
per shared parse in this consumer. Moving the payload to the front
still took 312 bytes. Prost took 128 bytes in either order. These are
**dev-loop measurements** on a single VM with one schema. They count
the bytes requested from the allocator, including growth. They do
not measure resident memory or retained input.

Use the updated generator for your own schemas. Updating `pbrs` alone
covers the bundled `google.protobuf.ListValue`. No change to field
numbers, serialization order or APIs is required.

## Recheck the results without building

From the repository root, use Python 3.10 or newer.

```sh
study=docs/evidence/repeated-child-growth-20261214
python3 -B "$study/growth.py" --summary
python3 -B "$study/growth.py" --case sharelowafter4
python3 -B "$study/growth.py" --case sharehighdouble4 --swap
python3 -B "$study/growth.py" --case sharehighafter5
python3 -B "$study/writes.py"
python3 -B "$study/writes.py" --trial
```

The [PK-04bl comparison](growth.py) checks pbrs and Prost on 114 input
and operation pairs with instruction counts and timings, plus 296
allocation controls. See the [reproduction steps](#reproduce-on-linux)
for source revisions, fixtures, CPU assignments and measurement rules.

## Why the fourth child matters

[One to three children](../repeated-child-runs-20261214/README.md)
normally fit in the initial vector with room for an append. The
previous [generator](../../../src/codegen/parse.rs) treated a fourth
tag as evidence of a long run. It divided all remaining bytes by an
estimate of one child's size. A large sibling inflated that estimate.

We tested whether checking **where the fourth child ends** could cap
that estimate without forcing growth on the next append. The parser
uses the length to look for a fifth identical tag. If the fourth child
fits and the next tag differs or the input ends, the hint is capped at
14 additional elements. This allows for four children, a second group
up to twice as long, an append and a one-child merge. Smaller hints
stay small. The vector can grow past that hint. The normal merge loop
still handles validation and nonminimal encodings. A truncated fourth
field reports an error after the first three children have been merged.

**Five or more identical adjacent tags still use the old estimate.**
A full scan added work to long lists. Estimating the space after the next
field added too much work on the five-child control. The limited check
also leaves tradeoffs. A larger second group can force another allocation,
and a fourth child still reserves more than the first three. This change
covers length-delimited child messages. Groups and maps use other paths.

## Allocation requests and instructions

The first group has a nonzero sequence number and an empty string in
each child. The 4 KiB payload follows it. A plus sign gives the number
of additional children after the payload. All rows use shared input.

| Field | Children | pbrs bytes, before → after | pbrs instructions, before → after | Prost bytes | Prost instructions |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | 4 | 49,416 → 1,032 | 1,720 → 1,514 | 128 | 1,233 |
| 1 | 4 + 1 | 49,416 → 1,032 | 1,903 → 1,696 | 384 | 1,984 |
| 1 | 4 + 4 | 49,560 → 1,032 | 2,381 → 2,175 | 384 | 2,563 |
| 1 | 4 + 8 | 49,776 → 1,032 | 3,063 → 2,868 | 896 | 3,546 |
| 1 | 5 | 49,416 → 49,416 | 1,876 → 1,887 | 384 | 1,905 |
| 1 | 8 | 49,560 → 49,560 | 2,344 → 2,355 | 384 | 2,484 |
| 1 | 32 | 50,712 → 50,712 | 6,088 → 6,099 | 1,920 | 7,538 |
| 48 | 4 | 49,416 → 1,032 | 1,757 → 1,558 | 128 | 1,360 |
| 48 | 4 + 1 | 49,488 → 1,032 | 1,967 → 1,769 | 384 | 2,389 |
| 48 | 4 + 4 | 49,704 → 1,032 | 2,450 → 2,251 | 384 | 3,068 |
| 48 | 4 + 8 | 49,920 → 1,032 | 3,145 → 2,964 | 896 | 3,937 |
| 48 | 5 | 49,488 → 49,488 | 1,915 → 1,933 | 384 | 2,472 |
| 48 | 8 | 49,704 → 49,704 | 2,389 → 2,407 | 384 | 3,147 |
| 48 | 32 | 51,144 → 51,144 | 6,181 → 6,199 | 1,920 | 8,561 |

Four consecutive children before a large field used **97.9% fewer
requested bytes** and 11–12% fewer instructions on both tag widths.
The split cases starting with four used 6–11% fewer instructions.
A subsequent append or merge still fit, including the 4 + 8 test.
Four children on borrowed input went from 53,528 to 5,144 requested
bytes, compared with 4,224 for Prost.

The original experiment covered runs of 4, 8 and 32. The reduction
in requested bytes for 8 and 32 was zero. Across all 410 pbrs cases,
requested bytes fell in 54 and stayed unchanged in the rest. Call counts never
changed. On 114 instruction comparisons the largest increase was
0.95% for 8 + 8 at field 48 (3,777 to 3,813). Five children at
field 48 added 0.94%. A 256-child run with no other field added
at most 0.05%. The four-child improvement meets the local
[work threshold](../../plan/world-class/README.md).

In the [previous](base/sharelowafter4.svg) and [updated](bounded/sharelowafter4.svg)
profiles for 1,000 four-child parses at field 1, `Repeated::reserve`
fell from 329,000 instructions to 192,000. `Kid::merge_inner` held
at 236,000. For 32 children at field 48, `Batch::merge_inner` rose
from [5,074,000](base/sharehighafter32.svg) to
[5,092,000](bounded/sharehighafter32.svg). In both links the timing
binary's `.text` grew by 384 bytes, from 354,493 to 354,877. Its
`.rodata` stayed at 26,121 bytes.

## What got faster?

The ratios divide the peer's CPU or elapsed time by the updated pbrs
time. **Above one favors updated pbrs.** Shared parses of four children
followed by the payload ran at 1.053–1.143× the previous speed and
0.649–0.686× Prost's speed. Across the four assignments, pbrs beat
Prost every time on 33 of 114 elapsed comparisons and lost every time
on 68. The other 13 were mixed or too close to call at three decimals.
None reached the 3× goal.

| Case | Previous CPU | Previous elapsed | Prost CPU | Prost elapsed |
| --- | ---: | ---: | ---: | ---: |
| sharelowafter4 parse | 1.074–1.129 | 1.075–1.143 | 0.652–0.668 | 0.649–0.666 |
| sharehighafter4 parse | 1.053–1.075 | 1.053–1.075 | 0.678–0.688 | 0.678–0.686 |
| slicelowafter4 parse | 1.032–1.067 | 1.034–1.068 | 0.880–0.899 | 0.882–0.899 |
| sharelowplusone4 parse | 1.046–1.079 | 1.062–1.080 | 0.839–0.867 | 0.831–0.866 |
| sharelowsplit4 parse | 1.048–1.071 | 1.049–1.071 | 0.864–0.926 | 0.863–0.927 |
| sharehighdouble4 parse | 1.038–1.047 | 1.038–1.048 | 0.998–1.022 | 0.998–1.018 |
| sharehighafter5 parse | 0.985–1.020 | 0.986–1.020 | 0.966–0.995 | 0.967–0.996 |
| sharehighsplit8 parse | 0.986–1.006 | 0.986–1.003 | 0.940–0.964 | 0.933–0.965 |
| sharehighafter32 parse | 0.988–1.004 | 0.987–1.004 | 1.031–1.050 | 1.024–1.050 |
| sharelowonly256 parse | 0.975–1.013 | 0.975–1.011 | 0.978–1.055 | 0.978–1.055 |
| sharehighonly256 parse | 0.971–0.986 | 0.969–0.985 | 1.082–1.136 | 1.082–1.136 |
| sharehighsplit32 parse | 0.967–0.991 | 0.964–0.988 | 1.042–1.102 | 1.043–1.102 |
| sharelowafter4 read | 1.052–1.082 | 1.052–1.082 | 0.566–0.598 | 0.564–0.591 |
| sharelowafter4 write | 0.983–1.015 | 0.983–1.009 | 1.439–1.524 | 1.447–1.533 |
| sharelowafter4 append | 1.085–1.112 | 1.086–1.114 | 0.910–0.939 | 0.909–0.929 |
| sharelowafter4 merge | 1.075–1.096 | 1.075–1.101 | 0.841–0.864 | 0.847–0.862 |
| sharelowafter4 clone | 0.989–1.014 | 0.987–1.014 | 0.495–0.509 | 0.492–0.499 |
| sharehighafter4 write | 1.013–1.039 | 1.000–1.030 | 1.452–1.536 | 1.459–1.545 |
| sharehighdouble4 append | 1.037–1.080 | 1.037–1.075 | 1.080–1.091 | 1.071–1.091 |
| sharehighdouble4 merge | 1.025–1.052 | 1.025–1.053 | 0.995–1.062 | 0.995–1.062 |
| sharehighafter32 read | 0.990–1.009 | 0.995–1.008 | 0.895–0.942 | 0.898–0.943 |
| sharehighafter32 write | 0.998–1.012 | 1.001–1.012 | 1.601–1.742 | 1.604–1.748 |
| sharehighafter32 clone | 0.972–1.019 | 0.972–1.025 | 0.176–0.181 | 0.174–0.179 |

Seven operations were slower than the previous build on all four
assignments. These were parses without the payload at field 1 (16 and
32 children) and field 48 (64 and 256), parses at field 48 with the
payload (256 and 32 + 32), and appending after parsing 32 at field 48.
The split 32 + 32 case reached 0.964–0.988× the previous speed. Recheck
it and `sharehighonly256` before increasing the lookahead.

For parsing and reading four field-1 children, p50 ranged from 180
to 181 ns previously, was 170 ns after the change and ranged from
110 to 121 ns for the two Prost builds. The corresponding p99 ranges
were 191–250, 171–231 and 111–171 ns. The empty clock control was
20/31 ns. The original timing runs recorded zero cgroup throttle events.
These are local samples and include scheduler noise. Kernel calls,
reflection and gRPC need their own comparisons.

### Why leave space for a merge?

The first candidate allowed 13 children. It requested just 960 bytes,
but after a 4 + 8 split and an append the next child could require
growth. We also found consistently slower writes on this host. The
[longer repeat](writes.py) uses 65,536 encodes per sample. It compares
the same pbrs executables from the main timings, with 16 randomized
blocks per assignment and reversed order in neighboring blocks.

| Four children | First trial elapsed vs previous | Final elapsed vs previous |
| --- | ---: | ---: |
| Field 1 | 0.930–0.948 | 0.995–1.015 |
| Field 48 | 0.949–0.975 | 1.030–1.049 |

The extra slot cost 72 bytes in this fixture and allowed both edits
without growth. It also removed the consistent write loss. We found
no difference in the number of write instructions or allocations.
The effect on other allocators, CPUs and working set sizes is unknown.
Check the saved [trial](trial13/) and final repeats with `writes.py`.
It prints the link, CPU, case and previous time divided by updated time
for process CPU and elapsed time.

## Reproduce on Linux

The source revision is `afb4b3307750d58e4e551f33570c2d1a4bd9727f`.
Its parent `c77fbe0fa8a16105f9a42baed7711fd31db05e22` supplies the baseline.
Use a fresh scratch directory, Rust 1.100.0, `protoc` 35.1,
Python 3.10 or newer, Valgrind 3.24, GNU sed and binutils. This VM ran
on AMD EPYC 9V74. Choose two available CPU IDs and swap them between
runs. Start at the repository root.

```bash
repo=$PWD
study="$repo/docs/evidence/repeated-child-growth-20261214"
revision=afb4b3307750d58e4e551f33570c2d1a4bd9727f
work=$(mktemp -d)
(
  set -euo pipefail
  cd "$work"
  bash "$study/build.sh" base
  bash "$study/profile.sh" base
  git -C "$repo" archive "$revision" src/codegen/parse.rs src/generated |
    tar -x -C src
  bash "$study/build.sh" bounded
  bash "$study/profile.sh" bounded
  python3 -B "$study/growth.py" --collect 4 1
  python3 -B "$study/growth.py" --swap --collect 1 4
  python3 -B "$study/growth.py" --results . --summary
  python3 -B "$study/writes.py" --record
  size -A {base,bounded}/{field,mirror}/field.time | grep -E 'field.time|^\.(text|rodata)'
)
```

[build.sh](build.sh) adds the schema to a scratch copy of the
[generated proof consumer](../../../tests/proof/codec_benchmark/).
Each peer parses the same bytes and must reproduce Prost 0.14.4's
canonical output and a summary of the fields. The
[driver](../repeated-child-runs-20261214/batch.rs.inc) uses the
[new fixtures](fixture.rs.inc). The build script makes its append and
merge checks start from a fresh parse, just like the timed edits.
Both edits must serialize to the same bytes as a Prost merge.
Both peers use a `uint32` and a UTF-8 string per child. The sibling
is field 9, with `Bytes` selected for Prost. Shared input clones
the same `Bytes` handle. Slice input borrows the same byte range.
The storage layouts, copying rules and retention costs can differ.

- `low` and `high` use child field numbers 1 and 48. The number at
  the end is the count. `before` and `after` place the payload at
  the front or back. `only` omits it. `empty` uses default children.
  `vary` cycles through strings of length 0, 3, 128 and 1.
  For split inputs the suffix counts the first group. After it comes
  the 4 KiB field and then one more child (`plusone`), another group
  the same size (`split`) or a group twice as large (`double`).
- `parse` includes drop. `read` adds up both child fields and the
  sibling length after parsing. `append` pushes a default child and
  `merge` merges another encoded default child, both after a fresh
  parse. `clone` copies and drops a prepared message. `write` cycles
  over 512 parsed values and clears a preallocated output vector.
- [profile.sh](profile.sh) uses separate binaries for allocation
  accounting and timing. The [checks](growth.py) require identical
  work across two links and verify that calls and requested bytes
  double from 500 to 1,000 operations. Instructions are Callgrind
  `packed_window` differences divided by 500. The raw [baseline](base/)
  and [candidate](bounded/) include hashes for each link.
- The [timing runner](../repeated-reservation-20261214/time_runs.py)
  warms up 2,048 operations. Each of 16 randomized blocks compares
  both peers in both builds on the same CPU. Adjacent blocks reverse
  the order. Each sample covers 4,096 operations, or 1,024 with 256
  children. Ratios use the median of paired observations. The summary
  reports the range over both links and CPU assignments and uses
  the faster Prost comparison for each. Sampled p50 and p99 include
  clock overhead, shown separately with an empty operation.

To reproduce the [earlier trial](trial13/), start in a separate checkout
of the source revision with the pinned conformance tools. In
`src/codegen/parse.rs`, change `SPLIT_ROOM` from `4 + 8 + 2` to
`4 + 8 + 1` and run `bash scripts/regen-generated.sh`. Repeat the
commands above in a fresh scratch directory. In place of the archive
step, copy the modified `src/codegen/parse.rs` and regenerated
`src/generated/` from that checkout to the corresponding paths under
`$work/src/src/`. The proof consumer regenerates its own `Batch`.
The saved trial contains the work counts and the longer write repeat.
Use `python3 -B "$study/writes.py" --trial` to check CPU assignments
and executable hashes against the saved measurements.

## Check the public APIs

Use a populated Cargo cache, the `thumbv7em-none-eabi` Rust target,
`cargo-deny` with a cached advisory database and the pinned Google source tree,
including `rust/test`. The [regression](../../../tests/repeated_storage.rs)
uses the bundled `TestAllTypesProto3`. Keeping four two-byte children
constant and growing just the shared payload from 4 KiB to 64 KiB
raised the old parser's requests from 21,976 to 349,656 bytes.
The test compares the two sizes with a short or a 128-byte fourth
child, then with 1, 4, 8 or 16 children beyond the payload. It checks
order, an append and a subsequent merge. After 0–8 more children in
these tests, neither edit may allocate. A separate `ListValue`
merge with a truncated fourth child must fail after appending all three
complete values, on both shared and borrowed input.

```sh
cargo test --locked -p pbrs --test repeated_storage repeated_
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime \
  --test differential_binary --test google_shared --test generated_wkt --test required_merge \
  --test wire_out_dyn --test generated_json --test generated_text --test generated_scalars \
  --test generated_oneof --test generated_map_value_depth --test dynamic_required_merge
cargo test --locked -p pbrs --test plugin repeated
cargo test --locked -p pbrs --test plugin protoc_plugin_generated_messages_compile_under_strict_consumer_lint_policy
cargo test --locked -p pbrs --test fuzz_parse --test conformance_json_output --test codegen_compat
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo +1.85.0 test --locked -p pbrs --no-default-features --test alloc_cell
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
proof=tests/proof/codec_benchmark/Cargo.toml
cargo +1.85.0 test --locked --manifest-path "$proof" --test output --test repeated_wire
cargo test --locked --manifest-path "$proof" --test output --test repeated_wire
cargo test --locked --manifest-path "$proof" --features owned-messages --test output --test repeated_wire
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
CARGO_BUILD_JOBS=1 bash scripts/test-rust-out-shared.sh --offline
```

For the [selected-byte comparison](../../../tests/proof/codegen_parity/bytes.md),
`protoc` must also find `google/protobuf/timestamp.proto`. For a standalone
[pinned build](../../../scripts/build-pinned-protoc.sh), use a scratch
tools directory.

```sh
tools=$(mktemp -d)
mkdir "$tools/bin"
cp "${PROTOC:-target/pinned-protoc-build/protoc}" "$tools/bin/protoc"
ln -s "$PWD/third_party/protobuf/src" "$tools/include"
export PROTOC="$tools/bin/protoc"
python3 -B tests/proof/codegen_parity/run.py --only bytes --output "$tools/controls"
```

On clean `afb4b33` the [Google v35.1 runner](conformance.json)
passed twice in required mode and once in recommended mode through
Edition 2023. Each pass reported 5,631 binary/JSON and 909 text
successes with zero skips or failures. The separate Rust shared suite
passed 248 checks across 19 upstream suites and one local suite, with
[seven documented exclusions](../../../scripts/test-rust-out-shared.sh).
The selected-byte proof passed 39 cases and 21 selector checks. It
also reproduced known gaps in duplicate-key removal and JSON/text
support when reflection is disabled for complex schemas.

## Where to continue

Use `sharelowafter5` and `sharehighafter32` for the remaining large
reservations. Compare an estimate based on bytes after the *next*
field, or defer the next growth decision until the vector fills. Keep
both tag widths, split inputs, mixed lengths, 1–4 and 256 children as
controls. Measure 4 + 16 as well as testing its correctness.
Measure the time and space cost of the extra collection allocation
against Prost before changing the message layout.

Revert the generator change and regenerate if child order, required
checks or error handling differ, or if a matched primary case regresses
by more than 1% in deterministic work. Recheck elapsed losses on
dedicated hosts before making any broader speed claim.
