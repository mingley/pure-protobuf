# Replacing a value in a Google-generated repeated field

**Changing one word now leaves the rest of the array in place.** Setting the
first of 256 fixed64 values fell from 101.25 to 3.55 ns of CPU per edit.
The [2× C upb](../../benchmarks/README.md#target-coverage)
goal remains open. The checked typed C path took 1.63 ns.

[Before · 83af17c](https://github.com/mingley/pure-protobuf/commit/83af17c6c29a5597b75e1623f5946dbc2ed82c1d) ·
[After · 6c5f9b2](https://github.com/mingley/pure-protobuf/commit/6c5f9b290db469f08a4c1d2a6556ab7c768dd639) ·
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
| 1 | set 0 | 22.75 | 3.55 | 6.42× | 16/16 | 3.10 | 1.75 | 0.495× |
| 8 | set 0 | 22.20 | 3.51 | 6.32× | 16/16 | 3.14 | 1.67 | 0.477× |
| 8 | set 4 | 22.30 | 3.50 | 6.46× | 16/16 | 3.18 | 1.73 | 0.488× |
| 8 | set 7 | 22.61 | 3.50 | 6.44× | 16/16 | 3.16 | 1.78 | 0.480× |
| 8 | cycle | 22.28 | 3.66 | 6.16× | 16/16 | 3.37 | 1.69 | 0.466× |
| 256 | set 0 | 101.25 | 3.55 | 28.83× | 16/16 | 3.17 | 1.63 | 0.486× |
| 256 | set 128 | 63.90 | 3.51 | 18.34× | 16/16 | 3.19 | 1.63 | 0.470× |
| 256 | set 255 | 22.29 | 3.50 | 6.30× | 16/16 | 3.15 | 1.63 | 0.468× |
| 256 | cycle | 64.98 | 3.62 | 17.69× | 16/16 | 3.41 | 1.63 | 0.461× |
| 2048 | set 0 | 658.65 | 3.33 | 194.49× | 16/16 | 2.99 | 1.63 | 0.491× |
| 2048 | set 1024 | 334.92 | 3.46 | 99.28× | 16/16 | 2.99 | 1.63 | 0.491× |
| 2048 | set 2047 | 22.17 | 3.34 | 6.49× | 16/16 | 2.99 | 1.63 | 0.490× |
| 2048 | cycle | 340.11 | 3.81 | 88.55× | 16/16 | 3.50 | 1.68 | 0.449× |

## Adjacent Rust operations

Read sums the entire field. Push builds and drops a fresh message. Parse
includes drop. Write serializes the populated message into fresh output.

| Length | Operation | Before | After | Before / after | Wins |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | read | 2.54 | 2.55 | 1.00× | 5/16 |
| 1 | push | 94.41 | 95.02 | 0.98× | 7/16 |
| 1 | parse | 121.20 | 125.33 | 1.00× | 8/16 |
| 1 | write | 47.04 | 45.66 | 1.02× | 12/16 |
| 8 | read | 8.10 | 8.08 | 1.00× | 7/16 |
| 8 | push | 148.48 | 138.92 | 1.08× | 15/16 |
| 8 | parse | 125.75 | 129.50 | 0.98× | 5/16 |
| 8 | write | 53.07 | 51.46 | 1.00× | 8/16 |
| 256 | read | 225.59 | 221.36 | 1.00× | 9/16 |
| 256 | push | 1089.74 | 711.14 | 1.57× | 16/16 |
| 256 | parse | 219.53 | 215.94 | 1.01× | 9/16 |
| 256 | write | 214.22 | 176.52 | 1.24× | 14/16 |

The one-word push and eight-word parse had 0.98× paired ratios.
The 256-word write used less CPU here, with no change in instruction
count. Repeat these controls on another build before inferring a change
in the encoder or parser.

## What changed

The old setter removed the element, pushed and popped the replacement,
then inserted it at the original index. Both removal and insertion moved
all later slots. Now push and set share conversion. Set checks bounds before
adopting a child or replacing an owned byte header. Strings and bytes still
search their retained headers during cleanup. Only scalar edits were timed.
A regression test checks that an unwinding external byte owner cannot
leave a hole in the array. The runtime copies its bytes and releases the
owner before replacing the previous value.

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

## Conformance

On [f8556fb](https://github.com/mingley/pure-protobuf/commit/f8556fb00f47b50ee6c5919c052c0961af454785),
which has the same runtime as the timing build, the
[native testee](new/native.json) passed 5,631 binary/JSON and 909 text
cases in each of three runs.

The strict Google-generated gate **still fails**. The
[before](base/rust-out.json) and [after](new/rust-out.json) runs agreed on
all counts and failure names. Both required runs passed upstream with
2,834 successes, 2,796 binary/JSON skips and all 909 text cases skipped.
The repository requires full coverage. Enforcing recommendations also
failed on [invalid UTF-8 in extension 133](../../upb.md#protobuf-conformance-by-rust-backend).
In verbose mode, all 6,540 case names and response categories on each
revision matched the [recorded reference](../kernel-google-conformance-20261207/cases.csv.gz).
Category agreement includes skips.

```sh
./scripts/test-rust-out-shared.sh
./scripts/conformance.sh --testee native
./scripts/conformance.sh --testee rust-out  # exits 1 on both revisions
```

## Replay

Local dev-loop run on December 16, 2026. Shared Linux x86-64 VM, AMD EPYC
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
