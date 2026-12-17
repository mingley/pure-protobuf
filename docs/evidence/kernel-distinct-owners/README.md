# How much work goes into owning distinct values?

**In a deep clone of 1,024 distinct eight-byte values, Rust spent 83.72%
of simulated instructions inside the glibc allocator.** C upb spent
1.55%. With jemalloc those shares were 66.93% and 1.01%. These are
instruction counts. For actual process CPU use the [paired comparison](../kernel-short-payloads/README.md).

[All 36 profiles](table.md) · [Raw traces](profiles/) · [Reproduce](#reproduce) · [Next experiment](../kernel-neighbor-copies/README.md)

## Where the instructions went

We cloned a parsed [Google-generated Rust message](../kernel-byte-payloads/copy.rs)
at [11a7f18](https://github.com/mingley/pure-protobuf/commit/11a7f18f97a633990d406f4cf8ec8de36ba7cad2)
and the [same message in direct C upb 35.1](../kernel-byte-payloads/copy.c).
Each operation owns a fresh result and frees it before the next one.
The kernel source matches the previous [two-build study](../kernel-short-payloads/README.md#measurement).
The C executable and descriptor hashes matched that study. All 14
heap measurements per input matched the earlier run
for all 13 extra inputs.

| Distinct values, glibc | Rust | C upb |
| --- | ---: | ---: |
| Allocate and resize | 246,758 | 909 |
| Free | 112,081 | 876 |
| Remaining creation work | 57,238 | 113,419 |
| Remaining destruction work | 12,505 | 154 |
| Caller | 19 | 21 |
| Total | 428,600 | 115,379 |

Each number is mean instructions per clone, rounded independently.
The [reader](check.py) accounts for all self costs in exactly 272 calls,
including the C driver's 16 warmups. It charges the whole stack below
`malloc`, `calloc`, `realloc` or `free` to the first such call. This counts
`realloc` calling `malloc` only once. Remaining creation work includes
arena bookkeeping, validation and copying. Inline loads and stores cannot
be isolated as a separate copy cost. Valgrind counts depend on the
allocator, compiler and machine. Hardware stall time and peak stack
remain unmeasured.

## What that implies for the kernel

A distinct copy makes 1,032 requests, peaks at 49,683 requested bytes
and retains that amount on clear until arena drop. Usable size was
66,160 bytes on glibc. [Heap records](heap.txt) list parse then clone, with requests, bytes,
live and usable bytes, the two sizes after clear and peak live bytes. The [current representation](../../../src/runtime/layout.rs)
requires a real `Vec<u8>` for each distinct nonempty header. A new
arena cannot keep pointers into a source that may be edited or dropped.
A buffer containing independent copies of every payload would need
a representation that also supports edits, transfer and arena fusion.

With 512 adjacent pairs, creation outside the allocator still cost
114,164 instructions against 113,419 for C. That motivated a targeted
comparison of equality and copy work before considering a change of
representation. The 32-label, cyclic, all-empty, split and short
controls remain in the table.

## Reproduce

Run on x86-64 Linux with Rust 1.100.0, protobuf 35.1, GCC 14.2,
Valgrind 3.24 and jemalloc 5.3.0. See the [direct C setup](../kernel-packed/README.md#replay)
for `UPB_INCLUDE` and `UPB_LIBRARY`. The archived [hashes](pins.sha256)
identify the binaries used here. Rust binaries can differ by build path.

```bash
d=docs/evidence/kernel-distinct-owners
python3 -B "$d/test_check.py"
python3 -B "$d/check.py" | diff -u "$d/table.md" -

export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
out=$(mktemp -d)
bash "$d/build.sh" "$out/build"
diff -u "$d/heap.txt" "$out/build/extras/base.heap"
bash "$d/profile.sh" "$out/build" "$out/profiles"
python3 -B "$d/check.py" "$out/profiles"
```
