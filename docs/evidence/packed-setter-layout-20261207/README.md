# A faster packed setter slowed a generated parse control

Initializing the decoded cell in `Packed::from_repeated` with
`OnceLock::from` cut median CPU time for constructing a generated
16-element message from 59.20 ns to 44.92 ns. In the same binaries,
parsing and dropping an existing 16-element message rose from 56.00 ns to
63.97 ns. The project retained the current implementation. The candidate
only affected the runtime. The generator and its public setter were the same.
[Diagnostic patch](candidate.patch) · [Earlier direct-vector experiment](../../benchmarks/packed-setter-20261109.md)

| Generated operation | Current pbrs, ns | Candidate, ns | Median paired candidate/current time | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Construct 0 IDs | 1.96 | 1.94 | 0.996 | 5/8 |
| Construct 1 ID | 56.68 | 44.50 | 0.774 | 8/8 |
| Construct 16 IDs | 59.20 | 44.92 | 0.741 | 8/8 |
| Construct 256 IDs | 91.93 | 82.36 | 0.876 | 8/8 |
| Replace 16 IDs | 97.35 | 64.88 | 0.670 | 8/8 |
| Parse and drop 16 IDs | 56.00 | 63.97 | 1.155 | 0/8 |

Prost constructed 16 IDs in about 8.2 ns in both builds. The construction
loop creates, populates and drops each message. The parsing loop reuses input
bytes prepared outside the timer and returns an owned message. Each process
first checks generated setters, replacement after parse, append, and wire
exchange with Prost. Both the runtime and a small consumer also compiled for
the alloc-only Cortex-M target. Hardware execution and Rust 1.85 were untested.
[Exact measured consumer](driver.rs) · [Original samples](confirm.csv.gz) · [Build and sample hashes](confirm-provenance.json)

The generated merge and drop routines had identical normalized instructions,
but the linker placed them at different addresses. A second experiment moved
the two binaries' text sections and compared the two default layouts, the two
moved layouts, and both pairs with matched parser page offsets. The candidate
took 1.148×, 1.029×, 1.149× and 1.032× the baseline parse time respectively.
It lost seven of eight pairs in each comparison. The 16-element setter took
0.740–0.771× the baseline time across those same four comparisons.
[Crossover samples](cross.csv.gz) · [Binary hashes](cross-provenance.json) · [Instruction and address checks](code-identity.json)

A separate rebuild ran the documented replay from a fresh source directory.
The 16-element setter again improved in all eight pairs, from 59.33 to
45.48 ns. Parse/drop took 65.03 ns in both default binaries. In the four
linker comparisons, the paired parse time ratios were 1.001, 0.995, 0.871
and 1.149. The benefit to construction survived the rebuild, while the
direction and size of the parse result depended on the consumer binary.
[Rebuilt baseline and candidate](rebuild-confirm.csv.gz) · [Rebuilt crossover](rebuild-cross.csv.gz) · [Rebuild hashes](rebuild-provenance.json)

Both experiments used Rust 1.100.0, protoc 35.1, Prost 0.14.4, thin LTO,
one codegen unit and one AMD EPYC 9V74 logical CPU on Linux 6.18.64.
Each process warmed up with 2,048 operations, then measured process CPU.
Each of eight blocks changed run order and used fresh processes. Both runs
recorded zero additional cgroup throttles. These are results from one host.
[Measured source](https://github.com/mingley/pure-protobuf/commit/715f3b0c9f195e07fa757053d59ca8fb498694da)

## Replay

With that toolchain and a Linux linker supporting ELF section placement, run
the following from the repository root. Set `BENCH_CPU` to an available CPU.
The output directory must be new. The replay builds both candidates in
isolation. Toolchain or source-path differences can change binary addresses.

```sh
BENCH_CPU=4 bash docs/evidence/packed-setter-layout-20261207/replay.sh "$PWD" /tmp/packed-setter-replay
```
