# What does the Google-generated Rust kernel do well?

**Large scalar clones and repeated short labels.** C upb still leads
on most inputs, particularly on independent byte buffers. This local
comparison covers the runtime behind `protoc --rust_out`. Native Rust
bindings, gRPC and serialization use [separate benchmarks](../../benchmarks/README.md).

[All 114 rows](table.md) · [Longer controls](longer.md) · [Replay](#rebuild-the-comparison) · [Current source](https://github.com/mingley/pure-protobuf/tree/71f38e33caa9ab9cc59b5afba00555ca46a9d744) · [Prior Rust](https://github.com/mingley/pure-protobuf/tree/eaf949585894c93a9e59e15edda4955ecea49b23)

| CPU per operation with drop | Prior Rust | pbrs | C upb 35.1 | Paired C / pbrs |
| --- | ---: | ---: | ---: | ---: |
| Parse 1,024 empty byte strings | 743 ns | **521 ns** | 9,752 ns | 18.57× |
| Parse 1,024 × 8 B, 26 distinct | 24.98 µs | **5.71 µs** | 10.19 µs | 1.80× |
| Parse 1,024 × 8 B, all distinct | 24.67 µs | 22.79 µs | **10.14 µs** | 0.44× |
| Clone 256 fixed64 values | 761 ns | **222 ns** | 940 ns | 4.23× |
| Clone 1,024 × 8 B, all distinct | 53.74 µs | 36.07 µs | **6.58 µs** | 0.18× |
| Clone one 512 B value | 131 ns | 137 ns | **50 ns** | 0.37× |

Of 57 parse rows, 6 reached 1.5× C in every CPU comparison. Of 57 clone
rows, 7 did. The 13 distribution controls include a repeat of the empty
1,024-value input. Counting that input once gives **5/56 parses and 6/56
clones**. Both builds ran on the same host. No multi-host qualification
or single-RPC latency follows from these results.

## Why does the number of distinct values matter?

The [original byte generator](../kernel-byte-headers/fixtures.py) cycles
through A to Z. [Additional inputs](controls.py) keep the same sizes but
vary the number of distinct values, order, collisions, empty fields and
UTF-8 content. For `draw16` and `draw32` the median C / pbrs parse ratios
were 1.80× and 0.45×. A small vocabulary alone does not guarantee reuse.

[Parsing](../../../src/runtime/decode.rs) checks one candidate per field
after 64 short fields with the same tag and width. Every byte must match
a validated field, including its tag and length. A miss leaves the
uncommitted block for normal decoding. A match shares an immutable
arena header. Each element still has its own slot and can be replaced.
Empty runs compare eight complete tag and zero-length pairs at a time.
Parsing the cycling input used 85 allocation requests, down from 1,165.
With all values distinct both versions made 1,165 requests.

[Cloning](../../../src/runtime/layout.rs) checks every slot before
copying scalars together. Nonempty byte payloads are copied into
independent destination storage. Grouping their headers reduced requests
from 2,063 to 1,158 for 1,024 distinct values. Entire blocks of empty
values share a static header, cutting clone requests from 1,039 to 6.

**Small inputs can regress.** Cloning one 512 B value took 136.7 vs
130.5 ns before. With four times the batch size the earlier Rust / new
ratios were 0.945× and 0.978× using the two identical baseline launches.
Parsing 32 distinct 512 B values (`long32`) reached 0.979× and 0.984×
in the longer check. The next work is to reduce independent ownership
costs and keep these controls visible.

## Allocation and instruction checks

[Parse before](parse-base.svg) · [Parse after](parse-fast.svg) · [Clone before](clone-base.svg) · [Clone after](clone-fast.svg) for 1,024 cycling values.

The [heap meter](heap.rs) runs separately. Each row lists the input,
then seven integers for parse followed by the same seven for clone.
They measure allocation and reallocation requests, cumulative requested
bytes, live requested bytes, live glibc usable bytes, requested and usable
bytes after clear, and peak live requested bytes. The peak treats realloc
as a replacement and excludes allocator-internal transient copies. Drop
must return both live counters to zero.

Across 122 inputs, requests fell on 7 parses and 35 clones. None grew
in requests, cumulative bytes, requested peak or requested bytes after
clear. glibc usable bytes grew by 16 on `split1024` parse and `mixed-256`
clone. Callgrind counted fewer instructions on 16/21 parses and 18/21
clones. Two parse and three clone counts rose, by at most 1.81%.
[72 arena-fusion cases](ownership/fast.heap) include the prior 54 and
18 larger donors. Twelve used less memory, with no increases.
[189 split packed runs](ownership/split.txt) retained identical allocation
traffic and canonical output.

## Measurement

On December 16, 2026, two fresh builds ran on logical CPUs 2 and 1 of
one Linux x86-64 AMD EPYC 9V74. Each used all 24 shuffled orders of the
earlier executable, the same binary again, the changed code and direct
C upb. No CPU quota throttling was recorded during the timed groups.
The [Rust](copy.rs) and [C](copy.c) clone drivers deep-copy an already
parsed source to a fresh arena and drop the copy. The [parse drivers](../kernel-packed-decode/README.md)
create, parse and drop a fresh message. Each verifies the expected bytes
outside the timed loop. Two malformed controls require rejection in all
implementations. The shared driver uses `read` as its command argument
for both operations. The executable selects the operation.

Each process warms up 16 batches and times 256. The [raw rows](first/parse/bytes/timing.jsonl)
record batch size `n` and total CPU ns, batch wall p50 ns and batch wall
p99 ns per arm. The table normalizes CPU by `256 × n` before pooling
both builds. Each ratio is a median of within-order ratios. The longer
check runs on the second build and repeats all cases below 0.99× prior
Rust in either build, plus small and all-distinct controls. It contributes
to [target coverage](../../benchmarks/README.md#target-coverage) only.

## Replay the saved results

From the repository root with Python 3.11 or newer, run the following
commands. The saved digests identify the binaries. The same validator
checks file contents when given a fresh build directory.

```bash
set -euo pipefail
d=docs/evidence/kernel-byte-payloads
python3 -B "$d/test_controls.py"
python3 -B "$d/table.py" | cmp - "$d/table.md"
python3 -B "$d/longer.py" | cmp - "$d/longer.md"
python3 -B "$d/verify.py"
python3 -B "$d/check_ownership.py"
python3 -B docs/benchmarks/test_targets.py
```

## Rebuild the comparison

Use a checkout containing both source revisions, Rust 1.100.0, locked
dependencies cached offline, protoc 35.1, GCC 14.2, Valgrind 3.24.0 and
Linux with glibc and cgroup v2. Set `UPB_INCLUDE` and `UPB_LIBRARY` per
the [C upb setup](../kernel-packed/README.md#replay). The SHA-256 of
`liblibupb.a` was `4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.
Choose two available CPUs. Finish all builds before timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
d=docs/evidence/kernel-byte-payloads
out=$(mktemp -d)
for phase in first repeat; do
    mkdir "$out/$phase"
    for op in parse clone; do
        taskset -c 2 bash "$d/build.sh" "$out/$phase/$op" "$op"
    done
    bash "$d/generated.sh" "$out/$phase/parse"
done
python3 -B "$d/verify.py" "$out"
for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
bash "$d/ownership.sh" "$out"
python3 -B "$d/check_ownership.py" "$out/ownership"
```

## Compatibility

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases in each pass through Edition 2023. The [Google Rust program](rust-out.json)
still skips 2,796 binary/JSON and 909 text cases and fails the recommended
[UTF-8 extension check](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
The shared suites passed 248 integration and eight unit tests with seven
documented exclusions. Strict-provenance Miri also passed the generated
[clone, mutation and fusion probe](empty.rs) and 12 focused tests.

```bash
cargo test --locked -p pbrs --lib --test upb_kernel --test fuzz_parse
./scripts/test-rust-out-shared.sh
./scripts/conformance.sh
./scripts/conformance.sh --testee rust-out
```

The last command currently exits with a failure. Run Miri with a prepared
nightly toolchain after the rebuild above.

```bash
export MIRIFLAGS=-Zmiri-strict-provenance
cargo +nightly-2026-12-06 miri test --locked -p pbrs --no-default-features \
    --features std --lib --test upb_kernel -- runtime::layout::tests runtime::arena::tests \
    repeated_strings_validate decoded_strings_keep long_repeated_labels \
    repeated_label_collision repeated_lengths_cross
cargo +nightly-2026-12-06 miri run --locked --manifest-path "$out/first/parse/empty/Cargo.toml"
```
