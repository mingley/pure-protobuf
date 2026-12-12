# How much does it cost to load a descriptor set?

**PK-18a · December 12, 2026 · dev-loop measurements.**
[`5960aed`](https://github.com/mingley/pure-protobuf/commit/5960aed0cd7d57f6c86527579b34e1f95adcda1c)
and [`d90ac6f`](https://github.com/mingley/pure-protobuf/commit/d90ac6f2e1b8bcdef765db14421fe9257d35ca2b)
load the same schemas through `DescriptorPool::from_file_descriptor_set`.
The hypothesis for A12 was that summing pairs of bytes would reduce the
serial work in each repeated lookup without changing cache placement. For message processing,
[keep the pool and descriptor across calls](../../guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors)
to skip the lookup altogether.

## Loading identical bytes again

The time columns show median process CPU nanoseconds per lookup on one
shared Linux x86-64 host. Ratios are medians of paired **before / after**
measurements. Every hit made zero allocation requests in both versions.

| Schema | Bytes | Before | After | CPU / elapsed ratio | Instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| Person | 437 | 373 | 77 | 4.83× / 4.84× | −69.30% |
| Nested messages and imports | 2,112 | 1,802 | 323 | 5.58× / 5.59× | −71.96% |
| Google descriptor.proto | 13,578 | 11,526 | 2,029 | 5.66× / 5.67× | −72.52% |
| Same, including source information | 76,742 | 65,838 | 12,107 | 5.44× / 5.46× | −72.61% |

[Before](base.svg) and [after](trial.svg) profiles cover the 13,578-byte
case. Including warm-up, `from_file_descriptor_set` fell from 22.34M
to 8.25M instructions. `parse_pool_inner` held at 2.78M, moving from
12.5% to 33.7% of the loader. The savings came from lookup.
These ratios compare two versions of pbrs. They say nothing about
message decoding, the gRPC transport or speed relative to another parser.

## When the cache cannot help

The process has 64 slots. Each retains the first descriptor set stored
there. A different input mapping to the same slot has to be parsed every
time. The [consumer](load.rs) first occupies the slot with a different
valid file, then checks that two loads return distinct descriptors.
The warm hit control checks the reverse using `Arc::ptr_eq`.

For a comparison that requires fresh pools on both sides, the consumer
repeatedly constructs and drops a pool from the same borrowed bytes.
pbrs takes the collision path. `prost-reflect` 0.16.5 uses `DescriptorPool::decode`
with Prost 0.14.4. Each implementation has already loaded the schema once.
The readings include each library's own validation and metadata handling.
These are different implementations with different representations.

| Schema | pbrs before / after CPU µs | Peer CPU µs | pbrs / peer requested bytes | pbrs instruction change |
| --- | ---: | ---: | ---: | ---: |
| Person | 19.85 / 19.18 | 16.01 | 77,941 / 32,543 | −1.94% |
| Nested messages and imports | 74.28 / 71.12 | 65.92 | 270,505 / 115,797 | −2.55% |
| Google descriptor.proto | 396.21 / 373.81 | 342.62 | 929,609 / 533,587 | −3.36% |
| With source information | 1,727.19 / 1,569.56 | 923.27 | 3,400,042 / 1,720,425 | −4.11% |

**All four fresh construction cases still lost to the peer.** pbrs
allocation counts and requested bytes stayed the same across revisions.
The peer could not load the repository's separate conformance descriptor
set in the initial probe. It is outside this four-fixture comparison.

### First load in a new process

`cold` and `peer-cold` time one call without priming either library. This
includes one-time initialization and cache retention. The small Person case
looked slower in the initial twelve pairs (0.839× CPU). In a [separate
120-pair check](first.json), its ratio was 0.992×, the same to three
decimals as the identical-binary control. The nested case gave 1.021×
against a 1.007× control. Treat these cold timings as inconclusive.
Clock reads matter at this scale.

## Why the new lookup returns the same schema

[The loader](../../../src/dynamic.rs) hashes the bytes to select a slot
and checks the full bytes before sharing. With 64 slots, multiplying the
rolling hash by 31 twice preserves its low six bits. A pair `a, b` adds
`31a + b` to those bits, so the two sums can run independently. An odd
last byte still uses the original single step. A miss now keeps the chosen
slot instead of hashing again.

Tests compare the old and new slot for every prefix at four starting
offsets. Equal-length colliding schemas load concurrently. A failed parse
leaves an empty slot available, and a different schema cannot replace an
occupied slot. The executable Rustdoc example edits a binary Duration with
the packaged descriptors. The [table API](../../../src/table.rs) only
links its descriptor builder when reflection is enabled.

## Review criteria

All four repeated lookups clear the [dev-loop instruction threshold](../../plan/world-class/README.md).
The collision controls used fewer instructions and the same allocations.
Revert if the slot or exact-match tests fail, or if replay against `5960aed`
shows a repeatable increase above 1% in instructions or allocations on a
hit or collision. Any new allocation on a hit fails that check. This local
probe covers descriptor loading separately from dynamic decode.

## Replay

From the repository root, check the archived [instruction and allocation
baseline](base.json), [new profile](trial.json), [paired clocks](samples.json)
and [first-load controls](first.json) with Python 3.11+. The first command
uses no network or builds.

```sh
d=docs/evidence/descriptor-cache-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --no-default-features --features reflect --lib
cargo test --locked -p pbrs --no-default-features --features reflect --doc DescriptorPool
RUSTDOCFLAGS='-D warnings' cargo doc --locked -p pbrs --no-default-features --lib --no-deps
RUSTDOCFLAGS='-D warnings' cargo doc --locked -p pbrs --no-default-features --features reflect --lib --no-deps
```

For new results, use both commit objects, Rust 1.100.0, Valgrind 3.24,
protoc 35.1 with its matching includes, GNU sed and binutils on Linux.
Choose an available CPU. Set `PROTOBUF_INCLUDE` if the headers are outside
the compiler's adjacent `include` directory. The runner verifies the four
input digests and runs the [cross-reader check](../reflection-person-20261207/src/main.rs)
for known fields, optional presence, edits and unknown data.

```sh
work=$(mktemp -d)
taskset -c 2 bash "$d/replay.sh" "$work/run"
```

- The original host was a shared AMD EPYC 9V74, CPU 2, glibc 2.41.
  Rust release builds use the [locked consumer](../reflection-person-20261207/consumer.lock).
  [Instructions](loads.py) subtract N operations from 2N and divide by N.
  Profiles store N and both totals, then request count, bytes requested
  and bytes returned for one operation in a separate counting process.
- [Timing](report.py) runs 12 paired rounds, rotating and reversing build
  order with shuffled cases. Each sample stores batch CPU and elapsed
  nanoseconds. A third invocation repeats the baseline executable. No hit
  control differed by over 1% in median paired time. The nested collision
  control varied by 2.74%. [Short cold repeats](first.py) also record
  whole-process minor faults. No request tails or isolated hosts were measured.
- Next, profile descriptor construction with and without source information.
  Separate option and comment storage from name resolution and table
  construction. Preserve imports, comments, reflection options and the
  [registration replacement controls](../reflection-person-20261207/pool-reuse/README.md).
