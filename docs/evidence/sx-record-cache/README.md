# Should packed fields cache short edits inline?

**Keep the current writer.** Two experiments cut a thousand-record
write from 1,014 allocation requests to 281 or 151. Both made repeated
writes more expensive. Even the closest variant exceeded the
[1% control limit](../../plan/world-class/README.md#scoreboard).

**PK-33c · local dev-loop · December 15, 2026.**
[Shipping SX results](../sx-record-edit/README.md#standard-sx-codec-cases) ·
[Replay all measurements](#reproduce) · [Test coverage](#compatibility)

## What changed in the experiments

The [shipping implementation](https://github.com/mingley/pure-protobuf/commit/822d61a35965a193c9811803dd456b3894754e46)
caches each edited field in its own byte vector. [The first patch](short.patch)
stores up to 15 bytes and their length inside the field's existing
allocation. [The second patch](explicit.patch) adds a distinct
16-byte variant and marks the choice to reuse the original input
explicitly. Separate builds of each force `packed_bytes` to inline.
All four builds stay outside the library.

The generic `PackedCodec::encode` takes a `Vec<u8>`. Both prototypes
lend it an empty thread-local vector when writing a short edited
`uint32` field on the standard runtime. The encoder takes the buffer
out of its cell before calling a codec. A nested call or unavailable
thread-local can start with a new vector. The field either copies
a short result into its own cache or takes ownership of the vector.
At most 16 bytes of vector capacity remain for reuse per thread,
in addition to the thread-local cell itself. Alloc-only builds skip
the scratch buffer. No public method or dependency changed.

## Where memory went

The [edit probe](../sx-record-edit/edit.rs) parses `Large`, sums
all counts, appends 99 to each record and writes to a fresh vector.
The first write below starts after the append. The full edit includes
all four stages. The shared run uses a cloned `Bytes` with a second
live owner. Prost 0.14.6 gets the corresponding input and also writes
fresh output.

| First sample | Shipping | 15 bytes | 16 bytes | Prost |
| --- | ---: | ---: | ---: | ---: |
| First edited write, requests | 1,014 | 281 | 151 | 14 |
| First edited write, requested bytes | 270,161 | 258,641 | 256,889 | 253,929 |
| Second edited write, requests | 14 | 14 | 14 | 14 |
| Full edit from a slice, requests | 6,444 | 5,711 | 5,581 | 4,226 |
| Full edit from shared input, requests | 6,442 | 5,709 | 5,579 | 4,225 |

Of the 1,000 edited fields, 852 fit in 15 bytes, 90 use 16 and
58 use 17. A spill takes the scratch vector, so the next field can
need a new one. [First and five-operation samples](trial-alloc.json)
count allocations and reallocations. The [16-byte trial](split-alloc.json)
averaged 149 requests for subsequent writes of newly edited messages.
Rewriting the same message uses an already populated cache.

The [storage probe](storage.rs) rebuilds the count fields from the SX
fixture, retains all fields after writing, and inspects their capacities.
The fourth column counts the capacity of decoded `u32` vectors in bytes.
The final three columns count separately allocated encoded bytes.
The field, box and decoded columns are the same for all three builds.

| Fields | Field bytes | Box bytes | Decoded bytes | Shipping | 15 bytes | 16 bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty | 8 | 0 | 0 | 0 | 0 | 0 |
| First record | 8 | 104 | 32 | 8 | 0 | 0 |
| 1,000 records | 8,000 | 104,000 | 38,400 | 16,232 | 3,296 | 1,856 |
| One long run, 2,560 values before the edit | 8 | 104 | 16,384 | 8,192 | 8,192 | 8,192 |

[Shipping](base-storage.csv) · [15 bytes](trial-storage.csv) ·
[16 bytes](split-storage.csv). Both ownership modes matched through
14–18 byte boundaries. These sizes exclude allocator overhead, record
containers, caller-owned input, output and thread-local memory.

## Why the caches failed

Each cell is the change in Callgrind instructions versus the shipping
build. Positive values cost more. [Compare all 23 operations](compare.py).

| Operation | [15](trial.json) | [16](split.json) | [15 inlined](inline15.json) | [16 inlined](inline16.json) |
| --- | ---: | ---: | ---: | ---: |
| First write after edit | -10.254% | -8.011% | -12.058% | -9.878% |
| Full edit | -4.918% | -4.653% | -5.308% | -5.058% |
| Second write after edit | +4.145% | +8.019% | +1.034% | +4.921% |
| Second write after edit, shared | +4.282% | +6.314% | +1.116% | +3.161% |
| First untouched write | +1.608% | +2.211% | +0.904% | +0.402% |
| Second untouched write | +3.435% | +3.220% | +0.643% | +0.429% |
| Mixed widths, full edit | +1.510% | -5.965% | +1.150% | -6.342% |
| Long run, full edit | +0.017% | +0.024% | +0.007% | +0.014% |

The inclusive cost of `prepare_32bit_bytes` for the first edited write
fell from 558,486 to 404,398 instructions in the 15-byte prototype.
See the [shipping](base.svg) and [prototype](trial.svg) profiles. On a
second write neither build entered that initializer, but the prototype
spent 18,704 instructions in a separate `packed_bytes` function.
[Inlining removed that call](calls.json) and left the cache lookup
itself above the limit. Counts reflect eight Callgrind windows per
case. Allocation and instruction windows exclude setup.

## CPU and latency

For the full edit, each row shows the **shipping / 15-byte / Prost**
medians across six blocks, one per ordering of the three builds.
Each block has 201 operations per build and case. CPU measures process
time. p50 and p99 measure elapsed time within a block.

| Input and logical CPU | CPU µs | p50 µs | p99 µs |
| --- | ---: | ---: | ---: |
| Slice, CPU 2 | 489 / 480 / 420 | 451 / 425 / 386 | 1,191 / 1,674 / 665 |
| Shared, CPU 2 | 467 / 460 / 443 | 433 / 435 / 409 | 829 / 677 / 850 |
| Slice, CPU 1 | 498 / 475 / 433 | 452 / 431 / 389 | 1,471 / 734 / 1,368 |
| Shared, CPU 1 | 502 / 488 / 448 | 444 / 437 / 412 | 1,125 / 1,365 / 850 |

For just the first edited write, median paired CPU fell by 12.9% and
10.5% on [CPU 2](times.jsonl) and [CPU 1](cpu1.jsonl) for copied
input, but rose by 15.5% and 7.6% for shared input. The mixed-width
edit used 5.4% and 7.8% more CPU. On [a separate CPU 2 run](inline15.jsonl)
the forced-inline build used 16.5% more CPU for the second edited
write on shared input and lost all six blocks there. Timings on this
shared VM varied. The instruction regressions suffice to reject the
experiments. The 16-byte variants stopped at profiling and focused
tests.

## Separate standard SX comparison

The rejected 15-byte prototype led Prost 0.14.6 in all ten medians
in both [pbrs-first](sx-codec.jsonl) and [Prost-first](prost-first.jsonl)
runs. It won 57 of 60 individual comparisons. `Small`, `Strings`
and `Nested` decode each lost once. Only `Numbers` exceeded 3×.
The standard driver encodes an unchanged message into a reused buffer.
It does not exercise editing. This result cannot establish an edit
speedup, a win over the native SX kernel or an RPC result.

The next comparison, PK-33d, focuses on `Small` decode. This message
has no packed fields, and its ranking against Prost has varied across
builds. Check decoding and dropping it separately from accessing every
field before selecting a runtime change.

## Compatibility

The [concurrency test](../../../tests/repeated_storage.rs) at
[`a57d2fc`](https://github.com/mingley/pure-protobuf/commit/a57d2fc25798e7053934999a6019b4b9f680f5d4)
starts from a nonminimal value, clones the field, edits it, races
two writers with a reader and appends again after the workers exit.
It covers 14–18 byte outputs from slices and shared buffers. All 376
library, runtime and storage tests passed on the unchanged implementation.

The 15-byte trial used that commit plus [short.patch](short.patch).
Its [conformance record](conformance.json) identifies the local trial
as `d5951450a523867ed3d6a3e8c543ef706d829fef`. The patch reproduces
its source. The v35.1 runner passed 5,631 binary and JSON cases and
909 text cases without skips in each of two required passes and one
recommended pass through Edition 2023. The 16-byte experiment added
[explicit.patch](explicit.patch). Both passed 164 std-only library
tests including signed and custom codec checks, plus 36 storage tests.
The three [baseline](base-guard.json) and [trial](trial-guard.json)
256-item decode controls agreed on allocations, requested bytes and
syscalls. Their instruction counts changed by less than 0.01%.
These controls alone would have missed the cached-write regressions.

## Reproduce

From the repository root, [replay the saved runs](replay.sh) with
standard shell tools and Python. The timing reports list shipping,
trial and Prost in that order. See [the operation definitions](../sx-record-edit/measurements.md#what-each-row-measures).

```sh
study="$PWD/docs/evidence/sx-record-cache"
bash "$study/replay.sh"
cargo test --locked -p pbrs --test repeated_storage edited_packed_uint32_publishes_one_encoding_across_readers
```

For a fresh run, follow the [SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
and [fixture notes](../sx-codec/README.md#reproduce-and-interpret).
These are local comparisons using reconstructed inputs on an AMD EPYC
9V74 Linux VM with a four-CPU quota, Rust 1.100.0, protoc 35.1 and
Valgrind 3.24. We could not verify a direct checkout of SX. Compare
its hashes before making a submission. [Binary hashes](hashes.txt)
identify the measured programs.

[Rebuild](rebuild.sh) in disposable worktrees. It reuses the PK-33b
probe, [captures allocation and instruction profiles](profile.py),
and measures retained storage. The builds labeled `inline15` and
`inline16` add only `#[inline(always)]` on `Packed::packed_bytes`
to their respective prototypes. Let compilation and profiling finish
before running timings. Pick two available CPUs. SX uses CPU 0.

```sh
work=$(mktemp -d)
bash "$study/rebuild.sh" "$work"
(
  cd "$work"
  taskset -c 2 python3 -B measure.py pair base trial times.jsonl
  taskset -c 1 python3 -B measure.py pair base trial cpu1.jsonl
  taskset -c 2 python3 -B measure.py pair base inline15 inline15.jsonl
  export GRPC_BENCH_ROOT="$work/public"
  DRIVERS="codec-pbrs codec-prost" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/sx-codec.jsonl"
  DRIVERS="codec-prost codec-pbrs" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/prost-first.jsonl"
)
bash "$study/replay.sh" "$work"
```

The [same conformance and decode checks](../sx-record-edit/README.md#reproduce)
apply in `src-base` and `src-trial`. A replay with staged patches
will carry a dirty source marker. To remove just the experiment
worktrees after inspection, reverse the patches first.

```sh
for role in base trial split inline15 inline16; do
  (
    cd "$work/src-$role"
    if [[ $role == inline* ]]; then
      sed -i '/^    #\[inline(always)\]$/N; /\n    pub fn packed_bytes(/s/^[^\n]*\n//' src/packed.rs
    fi
    git update-index --refresh
    if [[ $role == split || $role == inline16 ]]; then git apply -R --index "$study/explicit.patch"; fi
    if [[ $role != base ]]; then git apply -R --index "$study/short.patch"; fi
  )
  git worktree remove "$work/src-$role"
done
```
