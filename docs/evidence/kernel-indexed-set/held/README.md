# Updating a Google-generated repeated field in a loop

**Keep the mutable view when editing several values.** For 256 fixed64
values, cycling through a held view took 2.00 ns of CPU per edit.
Reopening the field took 3.24 ns. A checked C upb array still led at
1.39 ns with a held view. No case reached 2× C across all repeats.

[Before · 0196d06](https://github.com/mingley/pure-protobuf/commit/0196d06463d1758445f9183fd6505edc5edfe708) ·
[After · 941864b](https://github.com/mingley/pure-protobuf/commit/941864b7fce60fd8fdca6bf045b45c527f918f91) ·
[Benchmark overview](../../../benchmarks/README.md#google-wire-kernel) ·
[Replay](#replay)

For a generated `Batch` with at least 256 elements, the hot loop can use
one `longs_mut()` borrow.

```rust
let mut words = batch.longs_mut();
for i in 0..256 {
    words.set(i, i as u64);
}
```

## Results

Median process CPU in ns per edit. Ratios are medians of 24 paired trials.
The wins column compares the new Rust build with the previous Rust build.

| Index | View | Before | After | C upb 35.1 | Before / after | Rust wins | C / after |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | Fresh | 2.783 | 2.815 | 1.677 | 0.991× | 10/24 | 0.601× |
| 0 | Held | 3.688 | 1.971 | 1.418 | 1.864× | 24/24 | 0.710× |
| Cycle | Fresh | 5.499 | 3.242 | 1.727 | 1.728× | 21/24 | 0.543× |
| Cycle | Held | 4.198 | 2.002 | 1.393 | 2.133× | 24/24 | 0.698× |

[First run](timing.json.gz) · [Same-host rebuild](rebuild/timing.json.gz).
In the rebuild the four before/after ratios were 1.007×, 1.856×, 1.713×
and 2.118×. Fixed index with a fresh view changed direction. Both held
loops improved in every pair. The rebuild overlapped a separate compilation.
Both runs count toward the [2× target](../../../benchmarks/README.md#target-coverage).
Instruction and allocation counts were identical between builds.

## What changed

The [kernel writer](../../../../src/runtime/array.rs) handles both `push`
and `set`. Primitive types have no enum codec. Testing the concrete type
first lets the compiler remove the optional enum conversion even when the
mutable view crosses a function boundary. Generated enums still use the
codec. Index checks, message adoption and byte ownership are unchanged.

| Instructions per edit | Before | After |
| --- | ---: | ---: |
| Fixed, fresh | 43 | 43 |
| Fixed, held | 47 | 31 |
| Cycle, fresh | 86 | 49 |
| Cycle, held | 57 | 34 |

[Counts](profile.json) · [Before stacks](base-cycle-held.svg) ·
[After stacks](new-cycle-held.svg). All 25 [before](base/counts.json)
and [after](new/counts.json) controls from the [indexed setter study](../README.md)
had identical instruction and heap counts. Those controls include a different
caller with an index supplied at runtime, plus read, push, parse and write.
The size of the improvement depends on what the compiler can see at the call
site. The next useful check is a loop with the borrow and the writes in one
function, alongside this opaque-view case.

## Conformance

On `941864b` the [native testee](native.json) passed 5,631 binary/JSON
and 909 text cases on each of the three passes. The [Google-generated
testee](rust-out.json) still exits 1 under the strict gate. Both summaries
matched [the previous run](../README.md#conformance) apart from revision
and timestamp. Both upstream required runs accepted 2,834 successes and
2,796 binary/JSON skips and skipped all 909 text cases. Recommended
enforcement still fails on string extension 133. All 6,540 case names
and response categories including skips matched the [recorded Google
reference](../../kernel-google-conformance-20261207/cases.csv.gz).

## Replay

Use Python 3.11 or later at the repository root. To rebuild, cache the
locked crates, select protoc 35.1, and provide the C sources shipped
with Google's Rust package. The script checks the [C hashes](../upb.sha256).

```sh
d=docs/evidence/kernel-indexed-set/held
python3 -B "$d/timing.py"
python3 -B docs/benchmarks/targets.py --overview
UPB_INCLUDE=/path/to/protobuf-4.35.1-release/libupb CPU=2 bash "$d/replay.sh"
```

[The Rust driver](edit-view.rs) uses `protoc --rust_out` with `kernel=upb`.
[The C driver](edit-view.c) uses the same generated MiniDescriptor and
a cached field lookup. Both use a separate non-inlined function per edit,
compiler barriers and a bounds check. Fresh access resolves the mutable
array each time. Held access resolves it once per loop. Fixed and cyclic
indices are separate builds. A [wire check](profile.py) validates all
serialized bytes on 36 invocations. Each process checks all final values
again after round trip, outside the clock.

The [schedule](timing.py) runs all six orders four times per case,
shuffling cases, with 8,192 warmup writes and 1,048,576 measured edits.
Callgrind 3.24.0 separately counts 16,384 edits. Linux x86-64, one AMD
EPYC 9V74 logical CPU, Rust 1.100.0 `-C opt-level=3` and GCC 14.2
`-O3 -DNDEBUG`. No cgroup throttling recorded. Other machines, architectures
and element types remain unverified.
