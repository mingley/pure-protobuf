# Cloning repeated values with Google-generated Rust bindings

**Cloning 1,024 eight-byte values took 3.36 µs when 26 values
repeated, and 36.06 µs with all values distinct.** C upb took 6.70
and 6.53 µs respectively. The repeated case improved 10.68× against
prior Rust. The all-distinct case remains a large loss.

[All 114 measurements](table.md) · [Longer controls](longer.md) · [First attempt](initial/README.md) · [Rebuild](#rebuild-the-comparison) · [All benchmarks](../../benchmarks/README.md)

| Operation | Prior Rust | pbrs | C upb 35.1 | C / pbrs CPU | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: |
| Clone one empty value | 122 ns | 99 ns | **35 ns** | 0.360× | 0/48 |
| Clone one 8 B value | 131 ns | 132 ns | **35 ns** | 0.269× | 0/48 |
| Clone 256 × 8 B, 26 distinct | 9.00 µs | 2.45 µs | **1.73 µs** | 0.704× | 1/48 |
| Clone 1,024 × 8 B, 26 distinct | 35.84 µs | **3.36 µs** | 6.70 µs | 2.015× | 46/48 |
| Clone 1,024 strings, 16 distinct | 36.02 µs | **3.36 µs** | 6.50 µs | 1.921× | 46/48 |
| Clone 1,024 × 8 B, all distinct | 35.75 µs | 36.06 µs | **6.53 µs** | 0.183× | 0/48 |
| Clone 1,024 values, every eighth empty | 32.03 µs | 32.76 µs | **6.74 µs** | 0.204× | 0/48 |
| Clone 1,024 empty values | 981 ns | **832 ns** | 6,375 ns | 7.761× | 48/48 |
| Clone 256 fixed64 values | 220 ns | **183 ns** | 947 ns | 5.222× | 48/48 |
| Parse 1,024 × 8 B, 26 distinct | 5.76 µs | **5.72 µs** | 10.13 µs | 1.789× | 48/48 |
| Parse 1,024 × 8 B, all distinct | 22.88 µs | 22.92 µs | **10.20 µs** | 0.443× | 0/48 |
| Parse 1,024 values, every eighth empty | 54.04 µs | 54.76 µs | **10.29 µs** | 0.189× | 0/48 |

The target is at least 1.5× on **every** matched workload. Including
the longer controls, 6/57 parses and 7/57 clones met that floor on this host. The empty input appears twice
as a repeat control. No result here qualifies across hosts.

The cycling clone beat C in 48/48 pairs. It cleared the 1.5× floor
in 24/24 on the first build and 22/24 on the second. The [longer
runs](longer.md) also show small losses against the two launches
of prior Rust. Cloning eight fixed32 values had earlier / new CPU
ratios of 0.980× and 0.988×. For 32 twelve-byte strings, those
ratios were 0.986× and 0.982×.

## What changed?

The [decoder](../../../src/runtime/decode.rs) can represent repeated
strings and bytes with multiple slots pointing to an immutable header.
The [clone](../../../src/runtime/layout.rs) used to allocate even when
the source had already identified a duplicate. It now copies the first
64 slots into its own arena. For later complete groups of eight, each
exact source pointer match selects the corresponding **destination**
header. A miss, null or collision resumes ordinary deep copying.
An empty run can copy the static header directly. Each slot remains
independently replaceable. [Ownership and lifetime rules](../../unsafe-invariants.md)
also cover source drop and arena fusion.

The lookup table holds 256 pairs of pointers, 4 KiB on a 64-bit target.
It lives in a nonrecursive helper. It needs no heap allocation, and
addresses select candidates only. Different allocators can change hit
rates. The scalar path tests eight tags per loop, then checks the
remaining slots before copying. That change followed a [regression on
the second build](initial/longer.md).

## Where do allocation requests go?

| Cloned values | Earlier requests | New requests | Live bytes after clear, earlier → new |
| --- | ---: | ---: | ---: |
| One empty | 8 | 6 | 403 → 347 |
| One 8 B | 9 | 9 | 411 → 411 |
| 1,024 empty | 6 | 6 | 16,715 → 16,715 |
| 1,024 × 8 B, 26 distinct | 1,158 | 78 | 50,507 → 18,827 |
| 1,024 × 8 B, all distinct | 1,158 | 1,158 | 50,507 → 50,507 |
| 1,024, every eighth empty | 1,030 | 1,030 | 49,483 → 49,483 |

These shapes isolate costs in the [current array representation](../../../src/runtime/arena.rs).
The all-empty clone needs six requests including its slot storage. For
1,024 independent nonempty payloads add 128 blocks of headers and
1,024 buffers. Making every eighth value empty removes 128 buffers
while keeping all 128 blocks. The cycling case needs eight blocks
and 64 buffers. A single nonempty value uses a buffer, its header
and the pointer table. The public `FieldKind::Bytes` holds a pointer
to a `Vec<u8>` header. Replacing it with an arena slice would change
that interface.

Across 122 inputs, allocation counts, live bytes after clear and peak
bytes fell in 14 clone cases and grew in none. Parse counters stayed
the same. All [72 arena-fusion controls](ownership/fast.heap) and
[189 split packed runs](ownership/split.txt) retained their allocation
counts. Callgrind recorded fewer instructions on six of 21 clone probes
and more on 11. Ten increases were under 0.51%. The 1,024-empty clone
went from 14,104 to 25,089 simulated instructions. Use the timed CPU
row above to assess that tradeoff.

The separate [heap meter](../kernel-byte-payloads/heap.rs) records
[bytes](first/clone/bytes/fast.heap), [distributions](first/clone/extras/fast.heap)
and [numeric fields](first/clone/numeric/fast.heap). After the input name
come seven values each for parse and clone, in order of request count,
requested bytes, live bytes, allocator usable bytes, live and usable bytes
after clear and peak live bytes. Clear retains arena-owned blocks.
[Callgrind before](clone-base.svg) and [after](clone-fast.svg) show the
cycling input. Instruction counts and allocator observations are separate
from timing.

## Measurement

On December 16, 2026, two clean builds compared
[2ead65b](https://github.com/mingley/pure-protobuf/commit/2ead65b40166bb6c28e888d631b06372768bced9)
and [fd2a25f](https://github.com/mingley/pure-protobuf/commit/fd2a25f00ce682ce27ed9e01cea508a8099a3b3f)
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
p=docs/evidence/kernel-independent-bytes
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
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
Leave `PILOT` unset for the main results. Keep other builds and
benchmarks off the host during timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-independent-bytes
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
local suite passed 248 integration tests plus nine unit tests with
seven documented exclusions. Strict-provenance Miri passed 16 focused
tests, the generated edit and source-drop test, and the
[clone and fusion probe](../kernel-byte-payloads/empty.rs).

Use the [local compatibility checks](../../gap-audit.md#local-compatibility-checks-on-december-16)
at `fd2a25f` and the `out` directory from the build above.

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
    cloned_repeated_bytes_and_strings_keep_edits_local
cargo miri run --locked --manifest-path "$out/first/parse/empty/Cargo.toml"
```
