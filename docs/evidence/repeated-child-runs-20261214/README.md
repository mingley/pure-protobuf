# Repeated child messages before a large field

**Regenerate your Rust bindings** if you often receive one to three
child messages next to a large payload. For the bundled `ListValue`,
updating `pbrs` is enough. In a generated consumer with two children
and a 4 KiB payload, the previous parser requested **49,272 bytes**
on shared input when the payload came last. It used **312 bytes** with
the payload first. The new parser requested **312 bytes in both orders**.
Prost requested 128.

The [generator](../../../src/codegen/parse.rs) used to estimate the
number of children from every remaining byte. We expected a short
lookahead to eliminate the excess reservation without making the next
append more expensive. The generator now checks for a fourth matching
tag before acting on a large estimate. It can skip at most two child
payloads during the check. The actual decoder reads adjacent canonical
tags and small lengths directly, validates each child and appends only
completed values. Longer or truncated lengths go through the normal
span reader. Noncanonical tags return to the outer parser.

**Four or more children still need work.** A fourth matching tag with
a length byte can activate the previous hint even before the fourth
payload is validated. In the four-child test it still requested 49,416
bytes. Counting the whole run up front cost more instructions for some
one-byte tags. Reserving exactly enough space could force an extra
allocation on the next append or merge. The chosen scope leaves that
growth policy in place. Typical small children get four initial slots.
Large element types and existing destinations can grow differently.
Groups, delimited messages and maps keep their own parsers.

## Check the saved comparison

Run from the repository root with Python 3.10 or newer. No builds or
hosted jobs are needed.

```sh
study=docs/evidence/repeated-child-runs-20261214
python3 -B "$study/children.py" --summary
python3 -B "$study/children.py" --case sharelowafter2
python3 -B "$study/children.py" --case sharelowafter4 --swap
python3 -B "$study/children.py" --case sharehighafter32
```

The full [comparison](children.py) checks 93 operation and input pairs
with instruction and timing data, plus 143 allocation controls for each
peer. These are **dev-loop** results on one local VM. They apply to
generated Rust bindings. Direct kernel calls, reflection and gRPC need
separate measurements.

### Allocation requests and instructions

Each short run contains children with a nonzero sequence number and
an empty string. Both parsers receive the same shared input with
the 4 KiB field last. Bytes are summed allocation requests, including
growth. Resident memory and retained backing buffers were not measured.

| Child field | Count | pbrs bytes, previous → updated | pbrs instructions, previous → updated | Prost bytes | Prost instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 49,272 → 312 | 1,214 → 973 | 128 | 654 |
| 1 | 2 | 49,272 → 312 | 1,379 → 1,143 | 128 | 847 |
| 1 | 3 | 49,344 → 312 | 1,544 → 1,312 | 128 | 1,040 |
| 48 | 1 | 49,272 → 312 | 1,246 → 999 | 128 | 685 |
| 48 | 2 | 49,344 → 312 | 1,441 → 1,173 | 128 | 910 |
| 48 | 3 | 49,344 → 312 | 1,636 → 1,346 | 128 | 1,135 |

The six cases requested **99.37% fewer bytes** and used 15–20% fewer
instructions. Both pbrs builds made two allocation calls per parse.
Prost made one. With two children on a borrowed slice, pbrs requested
4,424 bytes and Prost 4,224. Allocation requests and calls never
increased in the measured cases. The largest instruction increase
was 0.64% for four children at field 1. That passes the local work
threshold. The timing results below show where each implementation
still loses.

The [previous](base/sharelowafter2.svg) and [updated](bounded/sharelowafter2.svg)
Callgrind profiles show the `Batch::merge_inner` subtree dropping from
872,000 to 718,000 instructions per 1,000 two-child parses. The same
[before](base/sharehighafter32.svg) and [after](bounded/sharehighafter32.svg)
comparison with 32 children at field 48 went from 6,184,000 to 5,074,000.
The child decoder itself was unchanged in both pairs. The timing
binary's `.text` section grew 928 bytes, from 353,325 to 354,253,
and `.rodata` stayed at 26,121 bytes on both links.

### What was faster?

Divide elapsed time or process CPU for the named peer by that for
updated pbrs. **Above one favors updated pbrs.** The six short runs
parsed 1.049–1.123× as fast as before. Prost won all six, with pbrs
reaching 0.521–0.672× its parse speed. The gap to 3× is still large.

| Case | Previous CPU | Previous elapsed | Prost CPU | Prost elapsed |
| --- | ---: | ---: | ---: | ---: |
| sharelowafter2 parse | 1.051–1.073 | 1.051–1.074 | 0.554–0.575 | 0.548–0.572 |
| sharehighafter2 parse | 1.061–1.091 | 1.060–1.092 | 0.603–0.618 | 0.600–0.623 |
| slicelowafter2 parse | 1.108–1.124 | 1.100–1.118 | 0.908–0.933 | 0.907–0.933 |
| sharelowafter4 parse | 0.983–1.039 | 0.987–1.033 | 0.605–0.631 | 0.603–0.629 |
| sharelowafter2 append | 1.079–1.130 | 1.079–1.124 | 0.564–0.579 | 0.559–0.576 |
| sharelowafter2 merge | 1.045–1.085 | 1.045–1.084 | 0.520–0.549 | 0.518–0.545 |
| sharelowafter2 clone | 0.978–0.990 | 0.953–0.995 | 0.437–0.470 | 0.429–0.463 |
| sharelowafter32 parse | 0.993–1.024 | 0.996–1.024 | 0.958–1.023 | 0.958–1.023 |
| sharehighafter32 parse | 1.043–1.059 | 1.043–1.059 | 1.076–1.099 | 1.077–1.100 |
| sharehighafter32 read | 1.021–1.042 | 1.029–1.046 | 0.930–0.973 | 0.929–0.968 |
| sharehighafter32 write | 0.992–1.002 | 0.989–1.002 | 1.710–1.751 | 1.716–1.758 |
| sharehighafter32 clone | 0.968–1.066 | 0.967–1.066 | 0.176–0.190 | 0.172–0.188 |

The operation matters. With 32 children at field 48 the updated
parser beat Prost by about 8–10%, then fell behind when we also
read the fields. Reusing the output vector favored pbrs. Cloning
that same batch was much slower than Prost. For the smaller two-child
field-1 case, cloning was also slower than the previous build on all
four assignments despite unchanged work counts. The generator change
targets parsing. Treat changes on unrelated paths as timing controls.

For parsing and reading two field-1 children, p50/p99 across the four
assignments were 160/171–210 ns previously, 140–160/161–180 ns after
the change and 90/91–120 ns for the two Prost builds. The empty
clock control was 20/31 ns. No cgroup throttling events were recorded.
These single-host samples include scheduler noise. They do not set a
production latency budget.

## Reproduce on Linux

The source revision is `db89650d52a4967013018a85e0ca7df2cc48c87d`. Its parent `f1a347bc56acce9e0fef613197e640de4997e7dc` supplies the
baseline. Use a fresh scratch directory, Rust 1.100.0, `protoc` 35.1,
Python 3.10 or newer, Valgrind 3.24, GNU sed and binutils. This VM ran
on AMD EPYC 9V74. Choose two available CPU IDs and swap them between
runs. Start at the repository root.

```bash
repo=$PWD
study="$repo/docs/evidence/repeated-child-runs-20261214"
revision=db89650d52a4967013018a85e0ca7df2cc48c87d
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
  python3 -B "$study/children.py" --collect 4 1
  python3 -B "$study/children.py" --swap --collect 1 4
  python3 -B "$study/children.py" --results . --summary
  size -A {base,bounded}/{field,mirror}/field.time | grep -E 'field.time|^\.(text|rodata)'
)
```

[build.sh](build.sh) adds the schema to a scratch copy of the
[generated proof consumer](../../../tests/proof/codec_benchmark/).
Each peer parses the same bytes and must reproduce Prost 0.14.4's
canonical output and a summary of the fields. The [Rust driver](batch.rs.inc)
also checks the appended or merged output against a Prost merge.
Both peers use a `uint32` and a UTF-8 string per child. The sibling
is field 9, with `Bytes` selected for Prost. Shared input clones
the same `Bytes` handle. Slice input borrows the same byte range.
The storage layouts, copying rules and retention costs can differ.

- `low` and `high` use child field numbers 1 and 48. The number at
  the end is the count. `before` and `after` place the payload at
  the front or back. `only` omits it. `empty` uses default children.
  `vary` cycles through strings of length 0, 3, 128 and 1.
- `parse` includes drop. `read` adds up both child fields and the
  sibling length after parsing. `append` pushes a default child and
  `merge` merges another encoded default child, both after a fresh
  parse. `clone` copies and drops a prepared message. `write` cycles
  over 512 parsed values and clears a preallocated output vector.
- [profile.sh](profile.sh) uses separate binaries for allocation
  accounting and timing. The [checks](children.py) require identical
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

## Check the public APIs

Use a populated Cargo cache, the `thumbv7em-none-eabi` Rust target,
`cargo-deny` with a cached advisory database and the pinned Google source tree,
including `rust/test`. The [regression](../../../tests/repeated_storage.rs)
compares both field orders on shared input and borrowed slices, with
empty, populated and mixed child messages. Before the fix, on a borrowed
slice, moving the 4 KiB sibling after one empty `ListValue` element raised
requests from 4,496 to 61,672 bytes. The merge check uses an existing
child, nonminimal encodings and a truncated child varint inside a
complete span. Only completed children survive and an append still works.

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

On clean `db89650` the [Google v35.1 runner](conformance.json)
passed twice in required mode and once in recommended mode through
Edition 2023. Each pass reported 5,631 binary/JSON and 909 text
successes with zero skips or failures. The separate Rust shared suite
passed 248 checks across 19 upstream suites and one local suite, with
[seven documented exclusions](../../../scripts/test-rust-out-shared.sh).
The selected-byte proof passed 39 cases and 21 selector checks. It
also reproduced known gaps in duplicate-key removal and JSON/text
support when reflection is disabled for complex schemas.

## Where to continue

Start with `sharelowafter4` and `sharehighafter32`. Compare a bounded
reservation for longer runs with the current parser, including the
first append or merge after parsing. Also test more than one run of
the same field separated by other data. Keep the ordinary allocation
and instruction checks on counts 1–6 and on 256-element lists without
a sibling. Check memory retained by individual children separately.
For short runs, compare the extra collection allocation with Prost's
inline vector before changing the layout of cold messages.

Revert the generator change and regenerate if child order, required
checks or error handling differ, or if a matched primary case regresses
by more than 1% in deterministic work. Recheck elapsed losses on
dedicated hosts before making any broader speed claim.
