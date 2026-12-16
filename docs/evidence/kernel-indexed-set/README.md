# Replacing a value in a Google-generated repeated field

**Changing one word now leaves the rest of the array in place.** Setting the
first of 256 fixed64 values fell from 101.08 to 3.46 ns of CPU per edit.
The [2× C upb](../../benchmarks/README.md#target-coverage)
goal remains open. The checked typed C path took 1.63 ns.

[Before · 83af17c](https://github.com/mingley/pure-protobuf/commit/83af17c6c29a5597b75e1623f5946dbc2ed82c1d) ·
[After · 36198bd](https://github.com/mingley/pure-protobuf/commit/36198bdf8f442a5a077fd0ad6b50c97094334497) ·
[Samples](timing.json.gz) · [Replay](#replay)

## CPU per edit

The [Rust driver](edit.rs) calls `batch.longs_mut().set(index, word)` on a
parsed message. The [C upb 35.1 driver](edit.c) uses the same MiniTable, a
cached field descriptor and a fresh mutable array lookup with a bounds check
per edit. Generic uses `upb_Array_Set`. Typed writes through
`upb_Array_MutableDataPtr`, modeling a typed accessor. Both use the C API
directly. We score against the faster typed path.

Times are medians in ns. Ratios use paired samples before rounding. Wins count
pairs where the updated Rust build used less CPU than the previous one.
Cycle visits every index in order, wrapping at the end.

| Length | Operation | Before | After | Before / after | Wins | C generic | C typed | Typed / after |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | set 0 | 22.21 | 3.45 | 6.46× | 16/16 | 3.07 | 1.68 | 0.486× |
| 8 | set 0 | 22.12 | 3.40 | 6.48× | 16/16 | 3.09 | 1.67 | 0.492× |
| 8 | set 4 | 22.10 | 3.41 | 6.49× | 16/16 | 3.07 | 1.70 | 0.496× |
| 8 | set 7 | 22.42 | 3.49 | 6.41× | 16/16 | 3.24 | 1.69 | 0.487× |
| 8 | cycle | 22.19 | 3.54 | 6.30× | 16/16 | 3.38 | 1.67 | 0.472× |
| 256 | set 0 | 101.08 | 3.46 | 29.19× | 16/16 | 3.15 | 1.63 | 0.489× |
| 256 | set 128 | 62.71 | 3.33 | 18.77× | 16/16 | 3.13 | 1.63 | 0.490× |
| 256 | set 255 | 22.45 | 3.40 | 6.46× | 16/16 | 3.00 | 1.63 | 0.491× |
| 256 | cycle | 65.55 | 3.56 | 18.61× | 16/16 | 3.41 | 1.63 | 0.468× |
| 2048 | set 0 | 646.32 | 3.33 | 193.73× | 16/16 | 2.99 | 1.64 | 0.492× |
| 2048 | set 1024 | 327.62 | 3.38 | 96.20× | 16/16 | 3.21 | 1.63 | 0.489× |
| 2048 | set 2047 | 22.04 | 3.64 | 6.48× | 16/16 | 2.99 | 1.63 | 0.477× |
| 2048 | cycle | 330.73 | 3.78 | 87.91× | 16/16 | 3.31 | 1.69 | 0.468× |

## Adjacent Rust operations

Read sums the entire field. Push builds and drops a fresh message. Parse
includes drop. Write serializes the populated message into fresh output.

| Length | Operation | Before | After | Before / after | Wins |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | read | 2.55 | 2.54 | 1.00× | 6/16 |
| 1 | push | 94.13 | 93.02 | 1.00× | 8/16 |
| 1 | parse | 119.34 | 118.21 | 1.01× | 9/16 |
| 1 | write | 46.26 | 45.84 | 1.01× | 11/16 |
| 8 | read | 8.07 | 8.05 | 1.00× | 11/16 |
| 8 | push | 146.63 | 133.95 | 1.11× | 15/16 |
| 8 | parse | 126.28 | 123.63 | 1.02× | 11/16 |
| 8 | write | 52.61 | 52.30 | 0.98× | 7/16 |
| 256 | read | 230.96 | 214.52 | 1.05× | 12/16 |
| 256 | push | 1062.19 | 680.59 | 1.57× | 15/16 |
| 256 | parse | 225.18 | 220.16 | 1.01× | 11/16 |
| 256 | write | 204.66 | 166.29 | 1.18× | 16/16 |

The eight-word write ratio slipped to 0.98× with 7/16 wins. The 256-word
write moved in the opposite direction. Both instruction counts stayed flat.
These controls provide no evidence for a general encoder speedup.

## What changed

The old setter removed the element, pushed and popped the replacement,
then inserted it at the original index. Both removal and insertion moved
all later slots. Now push and set share conversion. Set checks bounds before
adopting a child or replacing an owned byte header. Strings and bytes still
search their retained headers during cleanup. Only scalar edits were timed.

| Instructions per operation | Before | After |
| --- | ---: | ---: |
| First of 256 | 1,026 | 53 |
| Last of 256 | 218 | 53 |
| First of 2,048 | 36,083 | 53 |
| Cycle through 2,048 | 17,229 | 57 |
| Push all 256 | 17,736 | 10,834 |

[Before counts](base/counts.json) · [After counts](new/counts.json) ·
[Before stacks](base/edit.svg) · [After stacks](new/edit.svg)

Keeping allocation out of the populated accessor also helped push.
The first version raised the instruction count for a mixed parse by 1.39%.
The decoder now installs the first array with the already resolved field.
On that same case `mixed-1` fell from 9,277 to 9,037 instructions.
All 21 profiled parse controls matched or improved. Heap request counts,
requested bytes and frees matched on [all 72 fixtures before](base.jsonl)
and [after](new.jsonl). Each fixture also round-tripped.

## Replay

Local development run on December 16, 2026. Shared Linux x86-64 VM, AMD EPYC
9V74, one pinned logical CPU, no cgroup throttling observed. Rust 1.100.0
release, protoc 35.1 with `kernel=upb`, GCC 14.2.0 `-O3 -DNDEBUG`, Valgrind
3.24.0. Use Python 3.11 or later from the repository root.

```sh
d=docs/evidence/kernel-indexed-set
python3 -B "$d/timing.py"
python3 -B docs/benchmarks/targets.py --cases
# Fresh run with the locked dependencies cached and protoc 35.1 on PATH
UPB_INCLUDE=/path/to/protobuf-4.35.1-release/libupb CPU=2 bash "$d/replay.sh"
```

[Replay](replay.sh) verifies the [C source hashes](upb.sha256), rebuilds
both revisions in the same path and checks 52 serialized results at 0,
1, 17 and 4,099 edits against all four arms and an independent wire model.
Each timed edit process warms up with 8,192 writes, then checks all final
values outside the clock. [Timing](timing.py) counterbalances arm order
over 16 shuffled blocks. The generator, parse and final serialization are
outside the edit loop. Both drivers use non-inlined calls and compiler
barriers. Compiler and loop overhead matter at this scale.

[Callgrind and heap accounting](counts.py) run separately. Each edit
profile covers 1,024 operations or a full cycle, whichever is longer.
Adjacent operations use 16 iterations. Rows record length, operation,
iterations, total instructions and the three heap totals. No replacement
requested storage. These samples cover one build per arm on one host.
Independent builds, other hosts and other element types remain open.
