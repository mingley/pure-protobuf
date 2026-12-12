# Generated field order and the cost of editing a message

**GN-02b · dev-loop · December 12, 2026** on [`25ddd4a`](https://github.com/mingley/pure-protobuf/commit/25ddd4a263d5e9b0c4f2957bcf3ab6acd7fcda2f).

Use decoded values when comparing messages from different generators.
The same `oneof` can yield two valid encodings. A separate performance
trial reduced source size and slowed edits, so the generator stays unchanged.

## Oneof order

[Generate both bindings](order.sh) from [one schema](order.proto)
using the repository's locked [build script](../../../tests/proof/codec_benchmark/build.rs).
Field 4 holds the value 2. The `oneof` selects either field 1 or field 7.

| Selection | Google `protoc` 35.1 | Original `pbrs` | Prost 0.14.4 |
| --- | --- | --- | --- |
| `first = 1` | `08 01 20 02` | `08 01 20 02` | `08 01 20 02` |
| `last = 3` | `20 02 38 03` | `20 02 38 03` | `38 03 20 02` |

The [consumer](order.rs) reads Google's bytes with both Rust libraries,
serializes each value and cross-decodes the results. All assertions
passed. Prost derives the position of the `oneof` from its lowest tag.
The native writer uses the active tag. Both orders are [valid protobuf](https://protobuf.dev/programming-guides/encoding/#field-order).
See the [migration guide](../../guides/migration.md#serialized-byte-order)
for handling existing caches and golden files.

With `protoc` 35.1 on `PATH`, run this from the repository root. It uses
a new directory and the pinned original generator.

```sh
d=docs/evidence/writer-prefix-20261212
work=$(mktemp -d)
bash "$d/order.sh" "$work/order"
```

## Writer experiment

Some generated messages store less common fields in an optional
allocation. Both branches of `write_to` repeat the inline fields that
precede the first separately stored field. In the
[original example](../packed-fallback-20261212/README.md#next-experiment)
the first 132 lines were identical. The [trial](writer.patch) emits
those fields once, keeps a single presence check and preserves numeric
order in each branch. The downstream [field-order test](../../../tests/pbrs_build.rs)
also checks a sparse message with known fields 1, 3, 4, 6 and 7 and
unknown fields 10 and 2. The unknowns stay last in capture order with
absent, populated and cleared lists.

Pinned regeneration changed seven modules, including `struct.rs`.
Source fell from 5,561,966 to 5,523,207 bytes (666 fewer lines).
The comparison executable's `.text` fell from 1,161,549 to 1,152,893
bytes. These counts do not establish compile-time improvements.

### Measured writes

We added [eight cases](prefix.patch) to the [20 existing writes](../packed-sibling-20261212/README.md#same-output-different-cost).
Fields 1, 5, 13, 14 and 15 hold `int32` 150, `sint32` −1, `bool` true,
`string` Ada and `bytes` `00 ff`. They occupy 16 wire bytes. In
`prefix-kept` we also set and clear a packed sibling before measuring.
`prefix-mixed` adds packed int32 values at tag 31, a string at tag 44
and 16 fixed32 values at tag 81, bringing the output to 92 bytes.
`prefix-edit` alternates the first fixed32 between 0 and 1.

Prost and pbrs parse identical inputs before timing. Each call writes
to a reused buffer or returns a newly owned vector. Both peers edit the
same element where indicated. All outputs are compared with independent
expected bytes outside the timer. The ratio is median paired Prost CPU
divided by original pbrs CPU from [12 rounds](paired.json). The two
time columns are median process CPU ns per operation from a separate
[16-round comparison](long.json) between the two pbrs executables.

| Case | Buffer | Prost / original | Original ns | Trial ns | Trial slower |
| --- | --- | ---: | ---: | ---: | ---: |
| `prefix` | Reused | 3.03× | 43.28 | 43.43 | 10/16 |
| `prefix-kept` | Reused | 1.85× | 72.00 | 69.12 | 1/16 |
| `prefix-mixed` | Reused | 2.02× | 79.73 | 77.02 | 0/16 |
| `prefix-mixed` | Owned | 2.31× | 84.72 | 83.02 | 3/16 |
| `prefix-edit` | Reused | 0.70× | 228.69 | 236.40 | 13/16 |
| `prefix-edit` | Owned | 0.87× | 226.69 | 244.27 | 12/16 |
| `edit-kept` | Reused | 0.61× | 206.98 | 214.92 | 13/16 |

Across all 28 original cases, seven reached 3× on median paired CPU.
Three reached 3× on both CPU and elapsed time in all 12 rounds.
The trial kept all [20 separate instruction controls](controls.json)
within 1% of the original and changed no allocation counts or requested
bytes. Six cases exceeded the 2% CPU regression limit by median paired
time in the longer run. The [original](base.svg) and [trial](trial.svg)
Callgrind profiles cover `prefix-mixed`, including warmup. They do
not explain the timing losses on edits.

### Next experiment

For `prefix-edit`, sizing after an edit used one 64-byte allocation on
pbrs and none on Prost. The subsequent raw write used none on either
side. Try computing the checked length directly for concrete fixed32
storage, forwarding validated wire bytes and writing changed values in
bounded little-endian chunks. Keep this separate from the public codec
trait and the earlier [borrowed memory approach](../packed-direct-20261212/README.md).
Test repeated writes without edits, segmented output, byte order, all
28 cases and the 20 small controls before considering larger payloads.

## Reproduce the measurements

Read the [initial run](baseline.json), comparison and longer check without
building. The reporter reads the original timings and allocation counts.

```sh
d=docs/evidence/writer-prefix-20261212
for f in baseline paired long; do python3 -B "$d/writes.py" "$d/$f.json"; done
python3 -B docs/evidence/packed-sibling-20261212/probe.py --controls "$d/controls.json"
```

To rebuild, provision [pinned protobuf](../../../scripts/conformance.sh)
and use the [previous Linux prerequisites](../packed-empty-20261212/README.md#replay).
From the repository root, run `bash "$d/replay.sh" "$work/writes"`
with a new output path. The [script](replay.sh) changes only temporary exports. The
initial, paired and longer runs used 6 × 1,500, 12 × 2,400 and
16 × 10,000 batches of 64 writes. We shuffled cases and rotated build
order. The longer run reuses the instruction and allocation profiles.
Callgrind counts include loop and verification work. A separate binary
counts allocations.

[Tests at `04fe09d`](https://github.com/mingley/pure-protobuf/commit/04fe09d09cc79d6e1dad13b83ae47de95459b1ee)
passed on Rust 1.85 and 1.100. [Release-mode conformance](conformance.json)
covers the unchanged shipping generator through Edition 2023. The
isolated trial also passed the field-order test, 54 runtime tests and
the v35.1 runner twice for required cases and once enforcing recommended
cases. The timing host was shared Linux x86-64, AMD EPYC 9V74, glibc
2.41, Rust 1.100.0, thin LTO, one codegen unit and Valgrind 3.24.
Dedicated hosts, latency tails, direct upb C and C++, reflection and
gRPC remain outside this comparison.
