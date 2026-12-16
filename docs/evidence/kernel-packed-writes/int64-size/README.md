# Faster size queries for packed int64s

For 120 packed int64s, `serialized_len()` took **131 ns per call**, down
from 204 ns. Writing the same list into a new buffer took **297 ns**,
compared with **341 ns for C upb**. Boolean writes reached 1.5× C upb in
46 of 48 pairs. No write case reached that target in every pair.

[Previous Rust · `b4c4ea1`](https://github.com/mingley/pure-protobuf/commit/b4c4ea10127cd63f580805c17abc98e2726a3b96) ·
[Revised Rust · `962a30f`](https://github.com/mingley/pure-protobuf/commit/962a30fe9163284644e20766015dc297b5ac27bb) ·
[All nine C upb comparisons](../../../benchmarks/README.md#google-wire-kernel) ·
[First writer change](../varints/README.md)

## Size without writing

The kernel can calculate a message's wire size without serializing it.
For decoded `int64` values, the revised loop reads the signed slot
directly. It still handles other slot representations with the original
conversion. Fixed-width lists skip that loop.

| Packed input | Previous Rust | Same binary again | Revised Rust | Paired speedup | Faster pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 120 mixed-width int64s | 204.40 ns | 205.18 ns | 131.29 ns | 1.545× | 24/24 |
| Negative int64 and ten ones | 31.97 ns | 31.91 ns | 25.98 ns | 1.243× | 24/24 |
| Two wide int64s | 19.44 ns | 19.29 ns | 17.82 ns | 1.072× | 20/24 |
| Large mixed message | 61.11 ns | 61.16 ns | 60.04 ns | 1.030× | 17/24 |

Each column reports a median. Ratios use the unrounded CPU times from
each pair. On 120 integers, 17 of 24 pairs reached 1.5× the previous Rust
runtime. These are size queries in batches of 1,024. Timing each query
separately gave a 1.363× paired speedup. The driver that can also write
gave 1.472×. No external library is involved in these size comparisons.

We ran all six orders of the three Rust processes per build and CPU.
The [first build](a2.json) and its [other CPU](a1.json) use a different
path length from the [second build](b2.json) and [its repeat](b1.json).
All runs used one shared AMD EPYC host. Per size query the
[previous](base.svg) and [revised](final.svg) instruction totals were
3,196 and 2,382 on both builds. Neither allocated.

### Why separate the loop?

[Keeping the loop inline](held/inline.patch) cut CPU for the 120 values
but raised the large mixed case from 61.66 to 70.83 ns. Separating it
restored mixed-message performance in all four build and CPU combinations.
The [inline samples](held/a2.json) use the same measurement schedule.

The short fixed32 control was close. In the main run, the old / new
paired CPU ratio was 0.989× for 256 values. Longer checks
[on build A](long-a2.json) gave 1.008× and [on B](long-b1.json)
0.986×. A further 2,097,152 queries per launch gave a pooled ratio of
1.000× for fixed32, 0.993× for a wide suffix, 0.996× for empty and
1.023× for mixed. Individual groups varied. Keep these controls.

[Extended A2](control-a2.jsonl) · [A1](control-a1.jsonl) ·
[B2](control-b2.jsonl) · [B1](control-b1.jsonl)

## Write a fresh buffer

[Writer samples](a/peers.jsonl) cover all 24 process orders for the
previous Rust executable, the same executable again, revised Rust and
C upb 35.1. These use the same [generated consumers](../../kernel-packed/upb-write/README.md)
and [inputs](../../kernel-packed/cases.py) as the earlier screen.
Output creation and destruction count. Parsing happens before timing.
The Rust writer removed a temporary vector in [`525860a`](../varints/README.md).
The size helper added in `962a30f` runs during a separate size query.

On 120 int64s the old and new writers took 337 and 297 ns. The median
paired C / Rust ratio was 1.15×. Allocation requests fell from seven to
one and requested bytes from 667 to 163. C upb won 47 of 48 mixed pairs.
Both fixed-width intervals included 1×. The revised time probe gained
[5,764 bytes](a/size.txt) of executable code over `b4c4ea1`.

The [first](a/final.jsonl) and [second](b/final.jsonl) builds checked
154 operations each, including 52 instruction comparisons. Neither
increased allocation requests, requested bytes or frees. No instruction
control rose by more than 1%. The [139 suffix cases](a/extra.txt) and
[132 integer inputs](a/ids.txt) also passed their heap checks. Keep
the direct C baseline and the [short wall samples](a/timing.jsonl)
when changing the encoder. This is local evidence on one machine.

## Clean replay

A second capture from the committed source used the same machine,
two fresh builds and the same schedule. The [write samples](repeat/a/peers.jsonl)
gave 293 ns for 120 int64s against 336 ns for C upb. Boolean writes
still won each pair. They reached 1.5× in 22 of 24 pairs here and
24 of 24 in the main run. The public table uses the main run for
medians and counts both for coverage.

[Rebuilt size queries](repeat/a2.json) took 131 ns per call against
201 ns before. Across both runs, 120 int64s improved in 48 of 48
batched pairs. The median was 1.533× the earlier Rust implementation,
with 31 of 48 pairs at 1.5× or higher.

The short fixed32 ratio was 0.983× in the replay. Its [extended
control](repeat/control-a2.jsonl) also gave 0.983× across four groups.
Pooling the 48 extended pairs from both runs gave 0.996×, close to
0.995× for the unchanged executable against itself. Fixed32 remains
a sensitivity check. The measurements do not establish a speedup there.

## Correctness

The [regression test](../../../../src/runtime/encode.rs) compares size
with actual bytes for negative and edited values at payload lengths
around 127 and 16,383. The Google-generated shared suite passed 248 tests
with seven documented exclusions. [Native conformance](native.json)
passed all 5,631 binary and JSON cases and 909 text cases per run.

[Google-generated conformance](rust-out.json) still skips 2,796 binary
and JSON cases and all 909 text cases. The recommended invalid UTF-8
string extension test still fails. Those counts match `525860a`.
The pinned runner covers through Edition 2023.

## Replay

Run these offline from the repository root with Python 3.11 or later.

```bash
set -euo pipefail
d=docs/evidence/kernel-packed-writes
python3 -B "$d/int64-size/check.py"
python3 -B "$d/sizing/timers.py" "$d/int64-size"
python3 -B "$d/item-size/short.py" "$d/int64-size"
python3 -B "$d/item-size/short.py" "$d/int64-size/held"
python3 -B "$d/sizing/timers.py" "$d/int64-size/repeat"
python3 -B "$d/item-size/short.py" "$d/int64-size/repeat"
python3 -B "$d/varints/timing.py" "$d/int64-size/a"
python3 -B "$d/varints/timing.py" "$d/int64-size/repeat/a"
python3 -B docs/benchmarks/targets.py --kernel
```

For a fresh run, use the [build prerequisites](../sparse/README.md#reproduce).
Set `UPB_INCLUDE` to the absolute protobuf 4.35.1-release `libupb` path
and pick two available CPUs. The [driver](replay.sh) needs Rust 1.100.0,
protoc 35.1, a C compiler, Valgrind and the cached Cargo dependencies.
It checks the pinned C sources before building either Rust comparison.

```bash
tmp=$(mktemp -d)
CPU=2 SECOND_CPU=1 bash "$d/int64-size/replay.sh" "$tmp/run"
```
