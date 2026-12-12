# Appending packed values and sending whole messages

**PK-14l · December 12, 2026 · local diagnostic.** [Runtime change
`86ec778`](https://github.com/mingley/pure-protobuf/commit/86ec778b41f6799ae942acfce097664be3cab5a0)
reuses a packed field’s storage when merging borrowed slices. The baseline is
[`a822865`](https://github.com/mingley/pure-protobuf/commit/a822865241a80978da811354359423ae76091c36).
[Try the direct API](../../benchmarks.md#append-a-packed-payload) or
[see where generated messages still lose to Prost](#generated-bindings).

## Direct runtime callers

`Packed::append_bytes` used to validate a nonempty varint run, copy it into
a `Wire` and validate it again. Only the first run needs a copy to support
lazy decoding. On a merge, the decoder can read the caller’s slice directly.
Fixed-width values already used the slice. Both paths now reuse the field’s
box. A vector that needs to grow can still allocate.

The [public storage test](../../../tests/repeated_storage.rs) reserves
capacity, encodes, then appends. This used to allocate again. It now
makes zero allocation requests for both codecs with the standard library.
[Custom codec tests](../../../src/packed/wire_tests.rs) count validation
calls and exercise decode errors and panics. Invalid input leaves the field
unchanged. A decoder that fails after validation leaves an empty, reusable
field, even if it already wrote a prefix.

[The direct caller](append.rs) constructs a field, appends one, two or
eight identical runs and drops it. Both output bytes and values are
checked before timing. These are the eight-run results for `append_bytes`.

| Codec and values per run | Requests before → after | Requested bytes | Callgrind instructions | Before / after CPU and elapsed |
| --- | ---: | ---: | ---: | ---: |
| fixed32 × 32 | 12 → 5 | 2,752 → 2,024 | −45.34% | 2.21× / 2.29× |
| uint32 × 32 | 21 → 7 | 3,200 → 2,136 | −48.87% | 1.87× / 1.87× |
| fixed32 × 4,096 | 12 → 5 | 246,592 → 245,864 | −1.31% | 1.37× / 1.37× |
| uint32 × 4,096 | 25 → 11 | 319,936 → 268,920 | −19.42% | 1.37× / 1.37× |

Every multi-run slice case used fewer requests. All four single-run
cases kept their request counts. None of the twelve slice cases increased
instruction counts. Allocations and instructions are the primary signals
under the [local comparison rules](../../scoreboard.md#win-rules).
The clocks are noisy. Repeating the same executable for the small
eight-run varint case gave a CPU ratio of 0.907.

**Control for generated parsing.** Generated messages call `append_wire`,
which is unchanged. In the mixed caller, all twelve wire cases kept their
allocation counts and the largest instruction increase was 0.47%.
Eight runs of 32 varints still gave a before/after CPU ratio of 0.894
(0.905 with the alternate allocator). A caller containing both APIs can
compile differently. Removing the slice branch entirely gave identical
`.text` sections for both runtime-only wire builds. The generated CPU
and allocation binaries below also had pairwise identical `.text` sections.
Keep the mixed caller loss visible when changing this path.

## Generated bindings

[The second caller](cycle.rs) compares `TestAllTypesProto3.packed_fixed32`
against Prost 0.14.4. Each update builds from `0..n` or parses the same
borrowed bytes, optionally replaces the last value with `u32::MAX`,
queries the serialized length, writes one, two or eight times and drops
the message. Reuse clears a preallocated output for each write. Owned
creates and frees a new vector for each send. An untimed update verifies
every output against independently constructed bytes. Timed writes run
without intervening byte checks. The total of the lengths is checked afterward.

Cells below show median paired **Prost / pbrs CPU time** with default glibc
allocation. A ratio under one favors Prost. The 5 MB input contains
1,250,000 words. The [offline report](#replay) gives elapsed ratios too.

| 5 MB input | Output | One write | Two writes | Eight writes |
| --- | --- | ---: | ---: | ---: |
| Build | Reuse | 0.483× | 0.775× | 2.138× |
| Build | Owned | 0.821× | 1.000× | 2.024× |
| Parse | Reuse | 4.688× | 5.064× | 5.494× |
| Parse | Owned | 1.335× | 1.737× | 2.952× |
| Parse and edit | Reuse | 1.086× | 1.339× | 2.327× |
| Parse and edit | Owned | 0.891× | 1.133× | 2.121× |

Only **3 of 18** large cases reached 3× on both clocks. Five fell below
parity on at least one clock, including build and two owned writes
(0.986× elapsed). At 4,096 words all 18 reached 3× in this specific loop.
Five of 18 identical-binary controls at each size varied by over 2% on
at least one clock. These medians cannot establish a release speedup,
tails or a general result for generated operations.

## How much memory did a send use?

A fresh 5 MB message allocated another 5 MB during
[sizing](../packed-size-20261212/README.md#where-the-time-goes).
Here are the complete updates with one reusable write. Pairs are
**pbrs / Prost**. Minor faults cover the entire process, including
setup, verification, one warm-up and four measured updates.

| Source | Calls | Peak additional live bytes | Minor faults, default | Minor faults, alternate |
| --- | ---: | ---: | ---: | ---: |
| Build | 4 / 1 | 10,000,104 / 5,000,000 | 16,019 / 6,348 | 6,346 / 5,126.5 |
| Parse | 2 / 20 | 5,000,120 / 8,388,608 | 6,351 / 6,354 | 5,128.5 / 5,132 |
| Parse and edit | 4 / 20 | 10,000,120 / 8,388,608 | 16,022.5 / 6,353 | 6,349.5 / 5,132 |

A separate counting executable records one update after warm-up. Peak
counts live requested bytes above the starting allocation balance. It
excludes the input, reusable output, allocator overhead and any temporary
overlap inside `realloc`. RSS was not measured. Neither allocator setting
changed the requests. No major page faults occurred.

Raising the glibc mapping and trimming thresholds for **both** peers changed
the 5 MB build and one reused write from 0.483× to 2.182× CPU. The number
of large cases at 3× rose to 16 of 18, with nine identical-binary controls
outside 2%. This is a sensitivity check. Default allocation is the baseline.

## Replay

Read the saved [before](base.json) and [after](trial.json) profiles and
[default](samples.json) and [alternate](heap.json) measurements with Python
3.11+ from the repository root. No builds or network are needed for the report.

```sh
d=docs/evidence/packed-loop-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --lib --test repeated_storage slice_append
```

For a fresh comparison use a full checkout containing both commits,
the [Linux prerequisites](../packed-empty-20261212/README.md#replay),
GNU binutils, glibc and protoc 35.1. Choose an available CPU and an unused
output path. The script exports only the proof dependencies and checks
the pinned schema with protoc. It builds timed and allocation binaries
separately. The last step checks a runtime-only wire consumer.

```sh
work=$(mktemp -d)
taskset -c 2 bash "$d/replay.sh" "$work/run"
```

- This run used CPU 2 on a shared AMD EPYC 9V74, Linux x86-64, glibc 2.41,
  Rust 1.100.0 with thin LTO and one codegen unit, Python 3.12 and Valgrind 3.24.
  The alternate glibc mapping and trim thresholds were 16 MiB and 32 MiB.
- [Direct profiles](direct.py) record codec, API, words, runs, total instructions
  at 8 and 16 iterations, requests, requested bytes and peak. Subtract and
  divide by eight to remove fixed overhead. The [before](base.svg) and
  [after](trial.svg) flame graphs include warm-up for eight 32-value varint runs.
- [Timing rows](report.py) contain process CPU and elapsed nanoseconds for
  the batch, then minor and major process faults. Six direct rounds and eight
  generated rounds rotate order in both directions with shuffled cases. The
  control repeats the baseline executable. Generated batches use 256 updates
  at 4,096 words or four at 1,250,000. Each send count runs independently.
- The generated binaries had matching SHA-256 digests of `.text` before and
  after (`5a830ee2…` timed, `726c5c1e…` counting), as did the isolated wire
  caller (`0c254128…`). Checksums are build-specific.

## Next experiment

Separate the cost of allocating the encoded cache from writing the bytes.
Try computing the size of decoded fixed-width runs from their count, then
writing directly into the caller’s output using the existing checked byte
length. Preserve unread wire forwarding and the big-endian path. Compare
one-shot and repeated sends under both allocators, including small messages
and [frozen generated setters](../../codegen-compatibility.md#test-a-runtime-upgrade-with-frozen-bindings).
Reject any change that drops overflow checks or regresses parsed forwarding.
Use isolated hosts for timing and collect request tails separately.
