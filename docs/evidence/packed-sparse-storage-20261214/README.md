# Empty packed setters on sparse messages

For `repeated int32 ids`, calling `message.set_ids([])` on a new
message used to allocate storage just to hold an empty field.
[Regenerate the bindings](../../benchmarks.md#replace-or-refill-a-packed-field)
to skip that allocation. Existing values still get cleared. An empty
assignment does not free the container shared with other fields.

**Dev-loop only.** At `a9910a80c8b6db1475397f8a4469879f10a643c3`,
**4 of 25** generated `Rpc32` operations met 3× Prost. **10 trailed**.
The only new case to reach 3× was building a fresh message, assigning
an empty batch and dropping the message. The other three were reading
an empty message and serializing two messages with a warm size cache.
These results cover generated Rust bindings. They say nothing about RPC
throughput, direct C or C++ performance, reflection or other input mixes.

## What changed

[PK-04aj](../packed-clone-owners-20261214/README.md#next-experiment)
identified 224 extra requested bytes in the sparse RPC. The hypothesis
was that avoiding this allocation would cut work to set an empty batch,
clone that result or clear absent IDs before serialization. The base is
`76b4f770b34bf562c91553a1250661431f17b5a6`.

The [generator](../../../src/codegen/messages.rs) now collects the
entire iterator before touching a packed field stored off the parent.
If the result is empty and the parent has no storage for that group
of fields, the setter returns immediately. This also keeps the cached
size valid. A zero lower bound on the iterator alone says nothing about
the final length. The field still changes when the batch is nonempty
or the old field needs clearing. Public signatures, wire handling and
the 32-byte parent stay the same. The internal group may now appear as
`None` in derived debug output.

## Measured work

Ratios divide the old CPU time or the faster linked Prost CPU time by
the new CPU time in each pair. Each column shows CPU 4 then CPU 2.
Requests include reallocations. Bytes count the full size requested.

| Operation | Requests (old → new) | Bytes | Callgrind Ir | Old / new | Prost / new |
| --- | --- | --- | --- | --- | --- |
| Fresh empty assignment | 1 → 0 | 224 → 0 | 275 → 50 | 5.24 / 5.22 | 4.70 / 4.60 |
| Same, then clone | 2 → 0 | 448 → 0 | 593 → 104 | 4.62 / 4.48 | 2.84 / 2.85 |
| Parse a scalar, clear absent IDs, serialize | 2 → 1 | 226 → 2 | 649 → 373 | 1.46 / 1.49 | 1.64 / 1.64 |
| Fresh assignment of one ID | 4 → 4 | 356 → 356 | 663 → 664 | 1.00 / 1.02 | 0.45 / 0.44 |
| Fresh assignment of 16 IDs | 4 → 4 | 416 → 416 | 663 → 664 | 1.01 / 1.01 | 0.43 / 0.42 |

Prost requested no storage for empty assignments and just one allocation
of 4 or 64 bytes for nonempty batches. The eight other losses were cloning a
one-ID assignment, reading one ID after parse, cloning before or after
a read, cloning the populated message after a read, editing or forwarding
a one-ID message and the full one-ID clone cycle.

[Before](base-profile.json) and [after](trial-profile.json) cover the
first row. In the [old profile](base-1000.svg), `calloc` accounted for
32% of simulated instructions and dropping `Rpc32` for 44% inclusive.
The [new profile](trial-1000.svg) has no `calloc` and drop falls from
121 to 12 instructions per operation. The read and decode counters in
the JSON are zero because this window only sets and drops the message.

Individual p50/p99 in ns include the timer. Each entry gives CPU 4 and
CPU 2. The blank timer itself took 20/31 ns on both. Use batch times
for operations this short.

| Operation | Old | New | Prost linked with new |
| --- | --- | --- | --- |
| Empty assignment | 40/60, 40/60 | 20/31, 20/31 | 40/60, 40/51 |
| Also clone | 70/101, 70/120 | 30/50, 30/41 | 60/80, 60/70 |
| Clear after scalar parse and serialize | 80/101, 80/130 | 60/80, 51/61 | 80/91, 80/100 |

## Alternatives

- [Move the only packed handle into a sparse parent](inline/layout.patch).
  [This layout](inline/trial-1000.svg) grew `Rpc32` from 32 to 40
  bytes. On one ID, parse and read went from 368 to 144 requested bytes
  and four to three requests, confirming the 224-byte cost. The full
  one-ID clone cycle used five requests and 252 bytes in place of seven
  and 700. Old/new CPU was 1.22× on both CPUs. But empty reads went
  from 61 to 68 instructions with old/new CPU of 0.948× on both.
  Populated shared cycles also slowed down, to 0.983× and 0.978×.
  We left the layout alone.
- [Invalidate the cached size before collection](early/trial-1000.svg).
  The same empty assignments needed zero requests, but CPU ratios
  against Prost were 2.13× and 2.09×. The initial one-ID setter
  comparison flagged a 1.4–2.8% slowdown against the old code.
  Longer controls disagreed. Skipping cache invalidation on a no-op
  avoids this extra write and also leaves the cache intact if collection
  panics.

## Controls and limits

**Dev-loop decision for the setter.** This custom consumer applies the
[project comparator](../../../bench/devloop/src/main.rs) thresholds
from `compare_reports` to simulated instructions, allocation counts
and requested bytes. It records time separately. We did not run
`devloop compare` on these custom cases or measure locks and syscalls.

The three target operations cut both instructions and allocations by
more than 2%. All other cases kept their allocation counts. The largest
increase in any control was one simulated instruction (0.15%).
None of the five other setter controls took more than 1% longer on
both CPUs. In longer checks, the old/new CPU ratio for setting one
ID was 1.012 on both CPUs. Setting one ID then cloning measured 1.005
and 0.990, with elapsed ratios of 1.005 and 0.988. The timings are
too close to claim a gain here.

**A separate timing warning.** The joint executable showed a slower
unread one-ID clone on both CPUs (old/new CPU of 0.985 and 0.963).
This operation never calls the setter in its timed window. Instructions
remained at 514 and both builds requested 328 bytes in two allocations.
[Longer checks](recheck.py) of every one-ID case put that clone at
0.989 and 0.991, and the read and clone cycle at 0.984 and 0.985.
The cycle had measured 0.977 and 1.004 in the original comparison.

An [independent consumer](clone.rs) parses one ID and exercises
both the unread clone and the read and clone cycle. It never calls
a setter. Its [executable code](clone.sh) was byte-identical across
the two builds (289,447 bytes of `.text`, SHA-256
`2719b246562478f893281a889773e6a92162580036eda76b2d92b5bef6105326`).
This only establishes equality for that consumer. It does not explain
the timings in the executable that also contains the setters.

Unchanged Prost moved by over 2% on nine cases per capture. Treat the
small timing differences as unresolved. Revert the generator change and
regenerate if a primary control reproduces a regression over 1% in
work or an independent consumer confirms that cost in time. Also
revert for a conformance failure, a broken setter guarantee or a
return of the empty storage allocation.

## How to read the data

All operations use the same generated `Rpc32`, even when IDs are the
only field. The [build script](build.sh) adds versions of `Ids` and
`Rpc` with packed `int32` IDs to the existing [schema](../../../proto/codec_cases.proto)
in a scratch directory. `Ids32` is only a size reference (24 bytes
for both). Prost's `Rpc32` is 240 bytes. The parent sizes exclude heap
storage. No runtime dependency or benchmark-specific production path
was added.

The [consumer](sparse.rs) uses consecutive one-byte IDs. A suffix gives
the number assigned or present before the operation. `scalar` adds
`id = 7`. `full` fills all eight siblings, including a nested message
and one map entry. Before timing, both implementations check decoded
values and compare output with Prost after clearing, replacing and
appending. A separate test covers assigning to a new message and
cloning it.

- `set` includes default construction, copying an opaque slice through
  `set_ids(values.iter().copied())` or Prost's `ids = values.to_vec()`
  and dropping the message. `setcopy` includes cloning and dropping the copy.
- `clear` parses, assigns an empty slice and serializes. `edit` parses,
  appends 99 and serializes. `forward` parses and serializes directly.
  `cached` serializes after one output outside the timer. Every write
  uses a fresh vector.
- `read` parses and sums all IDs. `clone` and `warm` clone and drop
  an already parsed input, before and after reading the source IDs
  respectively. `cycle` parses, sums, clones, drops the source, sums
  the copy and drops it. `share` passes a clone of already shared
  `Bytes` to both decoders. Other inputs use borrowed slices.

[Capture](sparse.py) uses 16 paired shuffled blocks per CPU with
alternating build and peer order. CPU 2 used four times CPU 4's batch
sizes. We take medians of paired ratios. Meeting 3× requires CPU and
elapsed time on both captures against the faster linked Prost per
block. A loss means at least one metric below parity on each CPU.
Additional pbrs-only samples use 24 pairs at five times the batch
length for all setters and 32 pairs at eight times for one-ID cases.
The cgroup recorded zero throttling events during these batches.
Each tail distribution has 8,192 separate samples with nearest-rank
percentiles. A separate executable counts requests in two batches of
2,000. The Callgrind window subtracts the 500-iteration total from
1,000 and divides by 500.

## Replay

Run from the checkout root to check the saved samples and hashes.

```sh
study="$PWD/docs/evidence/packed-sparse-storage-20261214"
python3 -B "$study/sparse.py"
python3 -B "$study/recheck.py"
python3 -B "$study/sparse.py" --inline
python3 -B "$study/sparse.py" --results "$study/early"
```

A clean rebuild in the same path reproduced the [four binary hashes](paired.json)
for this comparison. Use the pinned Git history. We used x86-64 Linux on AMD
EPYC 9V74, Rust 1.100.0, ThinLTO with one codegen unit, Prost and
prost-build 0.14.4, protoc 35.1, Valgrind 3.24, GNU objcopy and Python
3.12. Choose a second allowed logical CPU other than the highest one.

```sh
(
    set -eu
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/clone.sh" base
    bash "$study/build.sh" trial
    bash "$study/clone.sh" trial
    cd sparse
    cmp base.text trial.text
    python3 -B "$study/sparse.py" --capture 2
    python3 -B "$study/recheck.py" --capture
)
```

For either alternative, start again with `build.sh base`, use `inline`
or `early` in place of `trial` and omit the standalone clone and
recheck commands. Add `--inline` to `sparse.py --capture 2` only for
the layout variant.

## Next experiment

The setter fix leaves parsing unchanged. In a separate
[wire probe](wire.rs), parsing an empty `packed_int32` (field 75,
`da 04 00`) into `TestAllTypesProto3` and checking the empty fields
made one 592-byte request for a slice and for a static `Bytes` handle.
An empty input and zero-length `packed_fixed32` or `packed_fixed64`
fields made none. Each result equaled the default and serialized to
zero bytes. Repeat in a scratch checkout with the storage test allocator.

```sh
(
    set -eu
    test ! -e tests/sparse_wire.rs
    cat tests/repeated_storage.rs "$study/wire.rs" > tests/sparse_wire.rs
    trap 'rm tests/sparse_wire.rs' EXIT
    cargo test --locked -p pbrs --test sparse_wire empty_wire_storage -- --exact --nocapture
)
```

Try skipping the cold group lookup for a zero-length payload in the
[generated parser](../../../src/codegen/parse.rs) after validating the
length. Check a zero between valid runs and a truncated length, both
input owners, real populated messages, nonempty reads and full cycles.
Keep the [existing ownership controls](../packed-share-20261213/README.md).


## Compatibility checks

The [new regression](../../../tests/repeated_storage.rs) observed one
allocation on the base and zero on the candidate. It checks a cached
scalar, an empty iterator that records polling, a nonempty iterator
with a zero lower bound, replacement and sibling preservation.
An [existing test](../../../tests/runtime.rs) checks a panicking iterator.

```sh
cargo test --locked -p pbrs --test repeated_storage empty_packed_setters
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test plugin --test pbrs_build
cargo test --locked -p pbrs --test onboarding adapter_descriptor_sets_match_pinned_protoc_and_generated_output -- --exact --ignored
# With protoc 36.1 on PATH
cargo test --locked -p pbrs --test plugin edition2024_ -- --ignored
cargo test --locked -p pbrs --test documentation
```

At the source commit, all 13 bundled files matched the generator.
The [pinned Google v35.1 runner](conformance.json) passed 5,631 binary
and JSON cases plus 909 text cases in each of three passes through
Edition 2023. The [Rust compatibility entry point](../../../scripts/test-rust-out-shared.sh)
passed 248 tests across 19 Google suites and one local suite, with
seven documented exclusions.

Stable passed 378 library, runtime, storage and differential tests.
Rust 1.85 passed 329 library, runtime and storage tests. Without default
features 17 storage tests passed. The alloc-only thumb build, rustdoc
with warnings denied, formatting, Clippy and the offline dependency
check passed. All 13 generated compatibility tests passed, including the
frozen setter and a fresh offline cross-version gRPC consumer.
The build and plugin tests passed 97 cases. Both additional Edition
2024 source tests passed with protoc 36.1 and the descriptor comparison
passed with pinned protoc 35.1. This covers specific Edition 2024
fixtures. Full Edition 2024 conformance remains open.
