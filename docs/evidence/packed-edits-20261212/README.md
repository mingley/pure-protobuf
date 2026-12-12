# When a packed fixed32 edit needs another allocation

**PK-14f · dev-loop · December 12, 2026** on [`ac2160f`](https://github.com/mingley/pure-protobuf/commit/ac2160fba4f11dd6acdd2ed17679d0e2930fded7).

The shipping writer can forward an unread packed field into a reused
buffer without allocating. A mutable view discards the saved payload.
The next size query can rebuild it, even when the caller sets the same
value. [Skip a redundant update](../../benchmarks.md#protobuf-and-code-generation)
if the application already reads the value.

## Application example

The [example](guard.rs) parses the same wire input with `pbrs` and
Prost 0.14.4. It updates word zero and encodes into an empty vector
with the exact capacity required. The optional comparison reads that
word before taking a mutable view. The [counter](guard.csv) includes
the comparison, update and encode. It excludes parsing, buffer setup
and any prior application read. Every output matched independent bytes.

| 4,096 words | Set unconditionally | Check first | Prost either way |
| --- | ---: | ---: | ---: |
| Unread, same value | 2 × 16 KiB | 1 × 16 KiB | 0 |
| Already read, same value | 1 × 16 KiB | 0 | 0 |
| Unread, changed value | 2 × 16 KiB | 2 × 16 KiB | 0 |
| Already read, changed value | 1 × 16 KiB | 1 × 16 KiB | 0 |

Sixteen words gave the same counts with 64 bytes per allocation. Prost
had already decoded the field during parsing. Avoid an inspection just
to forward an unread message. This check excludes peak memory and
the CPU cost of the comparison.

## Writer experiment

The [isolated trial](fixed32.patch) sizes from the validated run or a
checked word count. It forwards wire bytes and writes short decoded
runs as little-endian words through a 128-byte stack buffer. At 32
words the length prefix grows. The writer then uses the original byte
cache. The trial would require two additional runtime helpers in
generated code. Neither the helpers nor the generator change shipped.

For the [92-byte message](../writer-prefix-20261212/README.md#measured-writes)
with one edited value, sizing fell from 117.18 to 92.87 ns CPU and
from one 64-byte allocation to zero. The subsequent write rose from
78.41 to 80.14 ns. Both writers allocated zero during that phase.
The [original](base.svg) and [trial](trial.svg) Callgrind profiles
show the combined edit and write, including warmup.

The ratios below divide Prost CPU time by each writer's time, using
the median of [12 paired rounds](paired.json). Above 1 favors `pbrs`.
The time columns show median CPU ns per operation from the separate
[16 longer rounds](long.json). All rows use reused output except where
marked. Each timed operation includes the edit where applicable.

| Case | Prost / original | Prost / trial | Original ns | Trial ns | Trial faster |
| --- | ---: | ---: | ---: | ---: | ---: |
| One unchanged parsed field | 3.42× | 3.48× | 38.59 | 37.44 | 14/16 |
| Edit one field | 1.51× | 1.76× | 85.02 | 72.06 | 16/16 |
| Edit with a cleared sibling | 0.63× | 0.79× | 203.99 | 164.68 | 15/16 |
| Edit mixed packed fields | 0.73× | 0.90× | 205.98 | 170.58 | 16/16 |
| Edit 92-byte message | 0.69× | 0.82× | 229.46 | 194.88 | 16/16 |
| Edit 92-byte message, owned | 0.88× | 0.98× | 224.36 | 201.83 | 16/16 |

The trial won 127/128 CPU pairs across eight edited cases. Both builds
reached 3× on median CPU in 7/28 cases. Only 3/28 reached 3× on CPU
and elapsed time in every round for each build.

## Why the runtime stays unchanged

Eight of the [20 instruction controls](controls.json) exceeded the
1% limit. Writing 16 values repeatedly after a setter took 667 vs
617 instructions with reused output. The parsed version took 633 vs
627. At 256 values even the cached repeat rose from 871 to 929. These
are whole-iteration Callgrind counts. The generated test message files
shrank by 10,013 source bytes and the combined executable's `.text`
shrank by 3,024 bytes.

In the [large comparison](large.csv.gz), the trial moved the allocation
for a newly built 1 MB or 5 MB payload from sizing to writing. Total
requests and bytes matched the original in all 60 cases. Median paired
CPU time rose by over 2% in 11/40 default allocator cases and 5/20
[heap controls](../packed-fixed-20261212/README.md#why-check-the-allocator).
These shared-host results warrant a recheck before attributing a cause.

### Next experiment

Start with the two failing built-repeat cases. Separate the extra
work of packing 16 words again from re-entering the general cache
lookup at 256 words. Profile the setter, first write, unchanged repeat
and next edit separately. Try a fast return for an already encoded
payload before the length and write paths revisit the decoded values.
Check retained bytes, parsed forwarding and both sink modes. Retain
the 1% instruction and 2% timing limits. Keep the public codec and
runtime compatibility checks in scope.

## Replay

From the repository root, inspect the saved data without building.

```sh
d=docs/evidence/packed-edits-20261212
for f in baseline paired long; do
  python3 -B docs/evidence/writer-prefix-20261212/writes.py "$d/$f.json"
done
python3 -B docs/evidence/packed-sibling-20261212/probe.py --controls "$d/controls.json"
python3 -B docs/evidence/packed-direct-20261212/measure.py "$d/large.csv.gz"
cat "$d/guard.csv"
```

For a fresh run, use the [Linux prerequisites](../packed-empty-20261212/README.md#replay)
and [pinned protobuf build](../../../scripts/conformance.sh). Run
`bash "$d/replay.sh" "$(mktemp -d)/writes"`. The [script](replay.sh)
exports the original and trial sources to a new directory, regenerates
the trial and restores the original for the application example.
The original executables came from the previous run after a recursive
comparison confirmed byte-identical consumer, library and peer sources.
The [baseline](baseline.json), paired and longer runs use 6 × 1,500,
12 × 2,400 and 16 × 10,000 batches of 64 writes with rotated order.
A separate build counts allocations. The longer run reuses the paired
allocation and instruction data. Large writes use eight paired rounds.
The host ran Linux x86-64 on a shared AMD EPYC 9V74, glibc 2.41, Rust
1.100.0 with thin LTO and one codegen unit, and Valgrind 3.24.

[Tests at `cc2031f`](https://github.com/mingley/pure-protobuf/commit/cc2031f7f3d9d2e853c6601ad87dde77e64d4b23)
cover zero-allocation forwarding and repeats plus writes split inside
the edited word at 31, 32, 4,095 and 4,096 values. They passed on
Rust 1.85 and 1.100. [Release-mode conformance](conformance.json)
passed on this clean revision. The [guide example](../../benchmarks.md#protobuf-and-code-generation)
also passed with an absent, identical and changed value on both versions.
The isolated trial passed both test files and the same Google v35.1 runner twice for required cases and
once enforcing recommended cases through Edition 2023. Dedicated-host
tails, other architectures, reflection, Google kernel baselines and
gRPC are outside this experiment.
