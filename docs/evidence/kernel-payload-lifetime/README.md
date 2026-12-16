# Cloning repeated byte strings in Google's Rust kernel

**512 adjacent pairs took 19.17 µs to clone and drop, down from 30.39 µs.
C upb took 6.60 µs.** On one Linux host, that is 1.58× prior Rust and
0.34× C upb. With jemalloc the same input reached
1.43× prior Rust and 0.51× C. Rust saved 512 allocation
requests per copy. Neither allocator reached the 1.5× C target.

[All 114 results](table.md) · [Longer controls](longer.md) · [jemalloc](allocator.md) · [Lengths and runs](widths.md) · [Allocation profile](interpretation.md) · [Replay](#replay-the-saved-results)

| Input on glibc | Prior Rust | pbrs | C upb | Prior / new | C / new | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Clone 512 adjacent pairs | 30.39 µs | 19.17 µs | 6.60 µs | 1.58× | 0.34× | 0/48 |
| Clone 1,024 distinct | 30.31 µs | 29.95 µs | 6.58 µs | 1.02× | 0.22× | 0/48 |
| Clone 1,024, every eighth empty | 27.34 µs | 26.89 µs | 6.67 µs | 1.02× | 0.25× | 0/48 |
| Clone 1,024, cycle of 26 | 3.29 µs | 3.29 µs | 6.54 µs | 1.00× | 1.98× | 48/48 |
| Clone 1,024 strings, 16 distinct | 3.31 µs | 3.40 µs | 6.67 µs | 0.97× | 1.97× | 48/48 |
| Clone 1,024 draws from 32 | 35.05 µs | 35.37 µs | 6.66 µs | 1.00× | 0.19× | 0/48 |
| Parse 512 adjacent pairs | 22.02 µs | 22.00 µs | 10.07 µs | 1.00× | 0.46× | 0/48 |
| Parse 1,024 distinct | 21.96 µs | 21.86 µs | 10.07 µs | 1.00× | 0.46× | 0/48 |
| Parse 1,024, cycle of 26 | 5.63 µs | 5.54 µs | 10.10 µs | 1.01× | 1.81× | 46/48 |

**Overall, 5/57 parse and 10/57 clone cases** met 1.5× C in every CPU
pair, including available longer and allocator controls. For the paired
values, every one of 48 glibc and 48 jemalloc CPU pairs improved against
both prior Rust controls. On glibc, the two builds gave 1.587× and 1.575×
prior Rust. The 16-string dictionary was slower at 0.974× in the primary
runs and faster at 1.028× in the longer check. The smallest three
longer ratios among rows below 1× in both comparisons were as follows.

| Operation | Prior / new | Longer | Longer repeat / new |
| --- | ---: | ---: | ---: |
| Clone bytes `b32-8` | 0.993× | 0.982× | 0.992× |
| Parse bytes `labels32` | 0.988× | 0.986× | 0.991× |
| Parse numeric `mixed-256` | 0.979× | 0.987× | 0.984× |

## What changed

The [previous profile](interpretation.md) attributed most instructions on
distinct values to allocation and release. The public type points to
`Vec<u8>`. Each independent payload still needs valid ownership. Within
a destination, independently replaceable slots can share an immutable
header for equal bytes.

For [long runs](../../../src/runtime/layout.rs) of at least 256 byte or
string values, the clone checks the first and middle blocks for three
adjacent matches in each. This only selects a strategy. The grouping
pass compares the full bytes of each candidate, including length, for
nonempty values up to 32 bytes. It records starts in the final slot
array, copies one buffer per group, then fills all slots after the
[arena](../../../src/runtime/arena.rs) owns the boxed headers. No pointer
into the source survives the copy. Edits replace a slot. The
[generated test](../../../rust_out_shared/src/enum_map_regression.rs)
checks mixed lengths, empties, donor independence, fusion and edits.
See [pointer invariants](../../unsafe-invariants.md).

A [first version](https://github.com/mingley/pure-protobuf/commit/ffb4c61d2043ee17873a463069130b1e833d4230)
shared a header across slots 63 and 64. A later clone interpreted that
match as a reference to a repeating dictionary. The lookup soon missed,
making it allocate blocks for the remaining values. The final version
starts a fresh group after slot 63. This may copy one extra payload.

| Allocation requests for first → second clone | [Prior](prior.txt) | [First version](initial.txt) | [Final](final.txt) |
| --- | ---: | ---: | ---: |
| Distinct | 1,032 → 1,032 | 1,032 → 1,032 | 1,032 → 1,032 |
| Aligned pairs | 1,032 → 1,032 | 520 → 520 | 520 → 520 |
| Pairs after a single value | 1,032 → 1,032 | 521 → 1,158 | 522 → 522 |

Across [94 lengths and offsets](reclone.sh), the first version needed
more requests on the second clone in 48 cases. The final version needed
the same number in both generations for all 94. Compared with prior Rust,
57 used fewer requests, 37 tied. The meter records run length and offset,
then requests, total, live, usable, cleared, usable after clear and peak
bytes for each generation. The previous clone is built outside the meter.

## What the controls cost

- For 512 pairs, [requests and peak bytes](first/clone/extras/fast.heap)
  fell from 1,032 and 49,683 B to 520 and 33,299 B. Across 122 inputs,
  one clone improved, none grew and parse requests stayed unchanged.
  [Callgrind](first/clone/extras/fast.jsonl) measured 302,760 instructions,
  down from [447,471](first/clone/extras/base.jsonl). Distinct clones
  used 304 more instructions (+0.07%) and the same 1,032 requests.
- [Twenty additional inputs](widths.md) cover lengths 1–512, empty
  slots, partial runs, mixed widths and a single leading match. Their
  instructions cover eight copies divided by eight. The larger C
  verification buffers are confined to the [untimed driver](widths.sh).
- On both builds, the 835 sparse inputs, 35 donors and 189 split
  controls showed no growth in requested memory. Of [140 parent
  transfers](fused/fast.heap), all 20 with adjacent pairs improved and
  120 tied. At 32 clones, peak requested bytes fell by 524,288.
- In the x86-64 [before](first/clone/base.stack) and
  [after](first/clone/fast.stack) prologues, `clone_byte_items` pushes
  six registers and reserves 264 B. The run helper uses 88 B including
  saved registers on both builds. The new nonrecursive grouping helper
  uses another 168 B on its branch. The separate 4 KiB lookup table
  stays on the other branch. Whole-task peak stack remains unmeasured.

## Measurement

On December 16, 2026, two clean builds compared
[5b2f316](https://github.com/mingley/pure-protobuf/commit/5b2f3166c91e3dd7dfc3a84182ac2d49013ee584)
and [80f64fe](https://github.com/mingley/pure-protobuf/commit/80f64fe63bd0f989689fa967ce3ad4b433756bdc)
against direct C upb 35.1 on CPUs 2 and 1 of one Linux x86-64 AMD EPYC
9V74. The [Rust](../kernel-byte-payloads/copy.rs) and [C](../kernel-byte-payloads/copy.c)
clone drivers start with a parsed source and include dropping each copy.
Parse constructs, parses and drops a fresh message. The drivers verify
wire output separately and check malformed controls. The [additional
inputs](../kernel-byte-payloads/controls.py) include random draws, distinct
values, splits, collisions and UTF-8. No quota throttling occurred during
the timing groups.

Each input runs all 24 orders of the earlier executable, its identical
repeat, the new executable and C upb on each build. Each process warms
up for 16 batches and times 256. [Raw rows](first/clone/extras/timing.jsonl)
give operations per batch `n` and total CPU ns, batch wall p50 and
batch wall p99. Divide CPU by `256 × n`. Ratios are medians of paired
ratios. The separate longer check on build two uses four times the
batch size for cases under 0.99× prior Rust on either build plus
small and all-distinct controls. It contributes to target counts only.

[An extra run](../kernel-distinct-payloads/allocator.sh) repeats the 13 additional deep-copy inputs
on the same binaries under jemalloc 5.3.0 instead of glibc 2.41.
It checks the malloc and free bindings of both Rust builds and the C
peer. The 48 additional pairs per input count toward the strict targets.
The standard table uses glibc alone. Each workload is local to this host.

## Replay the saved results

From the repository root with Python 3.11 or newer.

```bash
p=docs/evidence/kernel-payload-lifetime
d=docs/evidence/kernel-byte-payloads
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
python3 -B "$p/memory.py" "$p"
python3 -B "$p/reclone.py"
python3 -B "$p/widths.py" "$p/widths.jsonl" | diff -u "$p/widths.md" -
python3 -B "$p/allocation.py" | diff -u "$p/allocation.md" -
python3 -B "$p/test_allocation.py"
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/evidence/kernel-distinct-payloads/allocator.py "$p" | diff -u "$p/allocator.md" -
```

## Rebuild the comparison

Use Linux x86-64, glibc, cgroup v2, Rust 1.100.0 with the locked crates
cached, protoc 35.1, GCC 14.2, Valgrind 3.24 and CPUs 1 and 2.
Use jemalloc 5.3.0 for the additional control. Set `JEMALLOC` to the
absolute library path if it differs from the Debian x86-64 default.
Set `UPB_INCLUDE` and `UPB_LIBRARY` per the [C upb setup](../kernel-packed/README.md#replay).
The SHA-256 of `liblibupb.a` was
`4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.
The [build wrapper](replay.sh) uses the previous study's drivers and
pins both Rust revisions. Use a checkout containing both commits.
Keep other builds and benchmarks off the host during timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-payload-lifetime
prev=docs/evidence/kernel-distinct-payloads
out=$(mktemp -d)
for phase in first repeat; do
    mkdir "$out/$phase"
    for op in parse clone; do
        taskset -c 2 bash "$p/replay.sh" "$out/$phase/$op" "$op"
    done
    taskset -c 2 bash "$d/generated.sh" "$out/$phase/parse"
done
python3 -B "$d/verify.py" "$out"
taskset -c 2 bash "$p/replay.sh" "$out" ownership
python3 -B "$d/check_ownership.py" "$out/ownership"
bash "$p/fused.sh" "$out"
python3 -B "$p/memory.py" "$out" capture
bash "$p/profile.sh" "$out/first/clone"
bash "$p/widths.sh" "$out/first/clone" > "$out/widths.jsonl"
python3 -B "$p/widths.py" "$out/widths.jsonl"
for rev in 5b2f316 ffb4c61 80f64fe ; do
    bash "$p/reclone.sh" "$out/copy-$rev" "$rev" > "$out/$rev.txt"
done

for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
bash "$prev/allocator.sh" "$out"
python3 -B "$prev/allocator.py" "$out"
```

## Compatibility

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases per pass through Edition 2023. The [Google Rust testee](rust-out.json)
still skips 2,796 binary/JSON and 909 text cases. It fails the same
[recommended extension check](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
This prevents a full conformance claim. The 19 upstream suites and one
local suite passed 248 integration tests plus eleven unit tests with
seven documented exclusions. Strict-provenance Miri passed 18 focused
tests, the generated independent-clone regression, and the
[clone and fusion probe](../kernel-byte-payloads/empty.rs).

Use the [local compatibility checks](../../gap-audit.md#local-compatibility-checks-on-december-16)
at `80f64fe` and the `out` directory from the build above.

```bash
cargo test --offline --locked -p pbrs --lib --test upb_kernel --test fuzz_parse --test repeated_storage
cargo +1.85.0 check --offline --locked -p pbrs --no-default-features --features std
cargo check --offline --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
./scripts/test-rust-out-shared.sh
./scripts/conformance.sh
# This returns a failure for the known extension case.
./scripts/conformance.sh --testee rust-out
```

```bash
export RUSTUP_TOOLCHAIN=nightly-2026-12-06 MIRIFLAGS=-Zmiri-strict-provenance
cargo miri test --locked -p pbrs --no-default-features --features std --lib --test upb_kernel -- \
    runtime::layout::tests runtime::arena::tests repeated_strings_validate decoded_strings_keep \
    long_repeated_labels repeated_label_collision repeated_lengths_cross
cargo miri test --locked --manifest-path rust_out_shared/Cargo.toml --lib -- \
    distinct_and_paired_byte_buffers_belong_to_the_clone
cargo miri run --locked --manifest-path "$out/first/parse/empty/Cargo.toml"
```
