# What a fresh destination costs

[Instruction breakdown and paired CPU results](allocation.md) · [Original measurements and rebuild](../kernel-distinct-payloads/README.md)

This replays the archived [Rust clone](../kernel-byte-payloads/copy.rs) at
[`b50394a`](https://github.com/mingley/pure-protobuf/commit/b50394a2f998e41eaad47afa50c161a413817423)
and [direct C upb 35.1](../kernel-byte-payloads/copy.c) measurements.
Both start with an already parsed source and drop each fresh copy. The
profiles and CPU measurements came from separate runs on one x86-64 host.

## Where the instructions went

For 1,024 distinct eight-byte values, 40.9% of the 447,471 simulated
instructions ran inside allocations for the payloads. Another 16.4%
ran in the single allocation for the header array. Freeing the buffers
and boxed slice together took 25.4%. Other allocator calls took 0.3%.
Outside allocator calls, arena teardown used 10,441 instructions and
the rest of the operation used 65,816.

The [saved stacks](../kernel-distinct-payloads/profile/fast.json) give
inclusive counts over eight copies. Count only outer Rust allocator
calls. Under `clone_byte_run`, the iterator fold allocates payloads,
while a sibling call directly under `from_iter` allocates their headers.
The `ByteHeaders` destructor combines buffer and boxed-slice frees in
one stack. Its cost cannot be split further here. For `same1024` and
`labels16`, fixed blocks combine header and payload allocations under
`append_byte_block`. The table includes them under **Other alloc**.
The short and 26-value cyclic controls have totals only.

**Difference** subtracts `split1024` from `unique1024` and divides by 128.
Both have 1,024 slots. Replacing every eighth empty slot with a distinct
value adds 394 simulated instructions per added buffer in this comparison.
That includes 179 in payload allocation, 111 in the combined frees and
72 in header allocation **even though the header array size is unchanged**.
This last cost can vary with allocator state. The difference does not
isolate a universal per-buffer cost or measure time inside the allocator.

## How far the CPU target is

Each CPU row uses the median per-operation time across 24 orders per
build, dividing CPU nanoseconds by `256 × n`. The two primary builds
and [jemalloc captures](../kernel-distinct-payloads/allocator.md) each
contribute 48 pairs per input. Longer controls use 24 pairs on build two.
The budget is median C CPU divided by 1.5. The cut needed at the median is
`max(0, 1 − median(C / Rust) / 1.5)`. The final column counts individual
pairs meeting the target. Zero median cut can still hide misses.

- Distinct values need 85.4% less CPU on glibc and 76.1% less on jemalloc
  at the paired median. The split input needs 83.7% and 73.4%. Eight
  distinct values still need about 75% less on either allocator.
- The 26-value cycle made 78 requests at both lengths. With 1,024 slots
  it reached 1.5× C in 46/48 primary pairs and 23/24 longer pairs.
  With 256 slots it reached the target in 0/48. Neither cyclic input
  has a jemalloc capture. The eight-string control also missed all 48
  glibc pairs. There are no archived jemalloc instruction stacks here.

## Ownership constraints

The public Rust [field type](../../../src/runtime/layout.rs) is
`FieldKind::Bytes(*const Vec<u8>)`. [Generated getters](../../../src/runtime/reflect.rs)
dereference the header and borrow its slice. A subrange of one big
allocation cannot back an independent owning `Vec` with a matching
deallocation layout. Sharing a donor's buffer would also fail the
[generated independence check](../../../rust_out_shared/src/enum_map_regression.rs).

[The follow-up](README.md) reuses a destination header only for
verified equal adjacent values on selected runs. The public field type
stays unchanged, and each slot remains independently
[replaceable](../../../src/runtime/array.rs). Distinct inputs still
require all their buffers. The profile above describes `b50394a`.

Replay from the repository root with Python 3.11 or later.

```bash
p=docs/evidence/kernel-payload-lifetime
python3 -B "$p/allocation.py" | diff -u "$p/allocation.md" -
python3 -B "$p/test_allocation.py" -v
```
