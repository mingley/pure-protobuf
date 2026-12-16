# Parsing repeated byte strings across empty values

**Parsing and dropping 1,024 values with every eighth empty took 20.63 µs,
down from 53.19 µs. C upb took 10.05 µs.** On this input, the median paired
speedup was 2.57× against earlier Rust and 0.49× against C upb. Rust cleared
1.5× C in only one of 48 pairs. The comparison covers CPU on one host.

[All 114 rows](table.md) · [Longer checks](longer.md) · [Replay](#replay-the-saved-results) · [Previous study](../kernel-independent-bytes/README.md)

| Input, 1,024 values | Rust before | Rust now | C upb | C / now | Pairs ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parse, every eighth empty | 53.19 µs | 20.63 µs | 10.05 µs | 0.49× | 1/48 |
| Parse, all distinct | 22.83 µs | 22.15 µs | 10.04 µs | 0.46× | 0/48 |
| Parse, cycle of 26 | 5.63 µs | 5.67 µs | 10.14 µs | 1.81× | 47/48 |
| Parse UTF-8, 16 labels | 5.97 µs | 5.92 µs | 19.86 µs | 3.33× | 47/48 |
| Clone, every eighth empty | 32.42 µs | 32.49 µs | 6.70 µs | 0.21× | 0/48 |
| Clone, all distinct | 36.26 µs | 36.20 µs | 6.57 µs | 0.18× | 0/48 |
| Clone, cycle of 26 | 3.32 µs | 3.30 µs | 6.52 µs | 1.96× | 48/48 |

Across both builds and all applicable longer checks, **3/57 parse
cases and 7/57 clone cases** reached 1.5× C on every CPU pair.
The suite includes a repeated empty-message control. The performance
goal remains open. No change to cloning, the native bindings or gRPC.

**Controls that missed.** The 26-value cycle reached 1.5× in 47/48
main parse pairs. Its clone passed 48/48, then 23/24 in the longer
check. Parsing 32 twelve-byte strings took 1,000 ns vs 981 ns before.
Paired prior / new CPU was 0.986× and 0.987× on the longer check.
Small numeric inputs also moved despite using a separate parser. Keep
the short-string regression visible when testing code layout and
allocator changes. The split result held on both builds at 2.56× and
2.58× against prior Rust.

## Why empty slots used to cost so much

The [split input](../kernel-byte-payloads/controls.py) interleaves 896
distinct eight-byte values with 128 empty values. The [arena](../../../src/runtime/arena.rs)
can put eight owned headers in a single allocation. Previously the
[decoder](../../../src/runtime/decode.rs) stopped a block at the first
empty field. Each run of seven needed individual headers and buffers.

After the array has capacity for a block, the parser can now gather
eight nonempty values past isolated gaps. It records at most seven
positions, then restores the static empty headers from right to left.
Consecutive gaps still use the empty-run reader. On a short block, a
different tag or a validation error, the decoder resumes at the first
gap and preserves the complete prefix on merge. Nothing borrows the
input. Editing replaces just one slot. [Generated tests](../../../rust_out_shared/src/enum_map_regression.rs)
exercise fused storage, cloning and dropping the source.

## Allocation and CPU costs

| Split parse and drop | [Before](first/parse/extras/base.heap) | [Now](first/parse/extras/fast.heap) |
| --- | ---: | ---: |
| Allocation and reallocation requests | 1,815 | 1,031 |
| Total requested | 78,059 B | 62,691 B |
| Peak live requested | 53,579 B | 46,339 B |
| Live requested after clear | 53,579 B | 46,339 B |
| glibc usable after clear | 68,120 B | 60,736 B |
| Callgrind instructions | [792,829](split-base.svg) | [398,258](split-fast.svg) |

Each nonempty payload still needs a buffer. The [new profile](split-fast.svg)
attributes about 32% of simulated instructions to arena drop, including
buffer deallocation. On all-distinct input, [instructions](fast.jsonl) rose 0.34%
against [earlier Rust](base.jsonl). These profiles exclude startup and
are separate from timing. The [old](base.stack) and [new](fast.stack)
x86-64 function prologues show the same six pushes and a stack adjustment
of 328 B and 408 B respectively. Whole-task stack peaks remain unmeasured.
Check other targets, allocators and hosts before generalizing.

[Heap records](../kernel-byte-payloads/heap.rs) list requests, cumulative
requested bytes, live requested and usable bytes, the last two after
clear, then peak live requested. Arena ownership lasts until drop.
Across the standard 122 inputs only the split parse changed request
counts. The [72 fusion controls](ownership/fast.heap) and [189 split
packed controls](ownership/split.txt) preserved request traffic.

[Additional controls](shapes.py) cover short and long runs, isolated
and consecutive gaps, prefix offsets and UTF-8. Both Rust executables
and C upb checked reserialization on both builds. Of 835 shapes per
build, 106 requested fewer bytes on parse. None increased requests,
peak live or retained requested bytes. Clone requests were unchanged.
Usable memory rose on three parses by up to 48 B and two clones by up
to 16 B. Among [35 further fused shapes](repeat/sparse/fast.fused),
15 requested less, none requested more, and three used up to 144 B
more usable memory. We measured glibc allocation sizes. Process RSS
remains unmeasured.

## Measurement

On December 16, 2026, two clean builds compared
[68f5d1d](https://github.com/mingley/pure-protobuf/commit/68f5d1dff7089af1420d09d2d75898e9cdf4207a)
and [df02f89](https://github.com/mingley/pure-protobuf/commit/df02f89794c670f86359686494783d5c078e4b31)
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
up for 16 batches and times 256. [Raw rows](first/clone/bytes/timing.jsonl)
give operations per batch `n` and total CPU ns, batch wall p50 and
batch wall p99. Divide CPU by `256 × n`. Ratios are medians of paired
ratios. The separate longer check on build two uses four times the
batch size for cases under 0.99× prior Rust on either build plus
small and all-distinct controls. It contributes to target counts only.

## Replay the saved results

Run from the repository root with Python 3.11 or newer.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-split-values
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
python3 -B "$p/shapes.py" "$p"
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/benchmarks/test_targets.py
```

## Rebuild the comparison

Use Linux x86-64, glibc, cgroup v2, Rust 1.100.0 with the locked crates
cached, protoc 35.1, GCC 14.2, Valgrind 3.24 and two available CPUs.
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
p=docs/evidence/kernel-split-values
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
python3 -B "$p/shapes.py" "$out/first/sparse" "$out/first/parse/bytes"
python3 -B "$p/shapes.py" "$out/repeat/sparse" "$out/repeat/parse/bytes" "$out/ownership"
bash "$p/profile.sh" "$out/first/parse"
for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
```

## Compatibility

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases per pass through Edition 2023. The [Google Rust testee](rust-out.json)
still skips 2,796 binary/JSON and 909 text cases. It fails the same
[recommended extension check](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
This prevents a full conformance claim. The 19 upstream suites and one
local suite passed 248 integration tests plus ten unit tests with
seven documented exclusions. Strict-provenance Miri passed 16 focused
tests, the generated empty-slot and source-drop test, and the
[clone and fusion probe](../kernel-byte-payloads/empty.rs).

Use the [local compatibility checks](../../gap-audit.md#local-compatibility-checks-on-december-16)
at `df02f89` and the `out` directory from the build above.

```bash
cargo test --locked -p pbrs --lib --test upb_kernel --test fuzz_parse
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
    empty_slots_in_long_runs_survive_fusion_and_edits
cargo miri run --locked --manifest-path "$out/first/parse/empty/Cargo.toml"
```
