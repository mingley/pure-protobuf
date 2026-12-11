# Nested generated message construction

**Dev-loop experiment, December 11. Both changes were held.** On
[`05e1321`](https://github.com/mingley/pure-protobuf/tree/05e1321f40036d9aef872476e5dc328a89163984),
initializing the child cache directly with `MemoCell::from(msg)` instead
of calling `set` on an empty cell sped up all three nested builders in
eight paired runs. It also slowed all eight leaf-only runs. That branch
never sets a child. Neither variant closes the gap to Prost.

## Results

Each cell is median process CPU in ns per operation, including drop.
The first three timing columns use [the same paired blocks](samples.csv).
The last column uses [a second comparison](noinline.csv) with a new baseline
measurement. The two sets use the same baseline binaries.

| Generated operation | pbrs baseline | Direct initialization | Prost 0.14.4 in the candidate build | Second baseline → direct with inlining disabled on `from_owned` |
| --- | ---: | ---: | ---: | ---: |
| Build depth 1 | 7.99 | 10.22 | 1.97 | 8.28 → 10.38 |
| Build depth 4 | 131.31 | 75.20 | 26.71 | 131.89 → 75.73 |
| Build depth 8 | 290.93 | 165.78 | 61.42 | 296.36 → 163.88 |
| Build an envelope | 69.13 | 48.74 | 12.76 | 69.08 → 50.08 |
| Parse and read depth 4 | 177.27 | 177.86 | 56.41 | 179.18 → 183.20 |

A [fresh build and rerun](rebuild.csv) with the direct patch reproduced
the tradeoff. Depth four fell from 132.27 to 75.16 ns, while depth one
rose from 8.27 to 10.30 ns. The depth-four full read was slower in seven
of eight pairs. The host was shared with local checks during this repeat.

Allocation counts and requested bytes were unchanged for pbrs throughout.
At depth four, both generators requested three allocations. pbrs requested
264 bytes and Prost requested 48. The next experiment should measure child
storage and the cost of accessing each level, preserving the leaf control
and the shared-wire path. A construction win alone cannot establish faster
full reads, RPCs or broad performance parity.

## Replay without building

Run from the repository root. All reports include the full controls and
per-pair ranges. A ratio above 1 means the candidate beat the **same
implementation's** baseline. Compare the pbrs and Prost time columns for
cross-implementation performance.

```sh
proof=docs/evidence/codec-nested-20261211
python3 -B "$proof/probe.py" --summarize "$proof/samples.csv"
python3 -B "$proof/probe.py" --summarize "$proof/noinline.csv"
python3 -B "$proof/probe.py" --summarize "$proof/rebuild.csv"
```

## Reproduce in a scratch directory

Use Linux, Cargo, Python 3, Git and protoc. To repeat the second variant,
change `variant=candidate` to `variant=noinline` in a fresh scratch directory.

```sh
repo=$PWD
proof=$repo/docs/evidence/codec-nested-20261211
variant=candidate
scratch=$(mktemp -d)
cp "$proof/build.sh" "$proof/nested.rs" "$proof/probe.py" "$scratch/"
cp "$proof/$variant.patch" "$scratch/candidate.patch"
(cd "$scratch" && bash build.sh "$repo" && python3 -B probe.py --run)
```

[Build script](build.sh) · [Workloads](nested.rs) · [Sampling and checks](probe.py)
· [Direct initialization](candidate.patch) · [Second variant](noinline.patch)

The build extracts the pinned codec consumer, keeps its schema, generator,
allocator counters and release profile, and replaces the benchmark loop.
Each process checks cross-codec serialization, clone mutation, replacement,
duplicate-child merge and shared forwarding before warmup. The driver pins
all processes to one CPU, alternates build and peer order in eight timing
blocks and repeats two allocation blocks in separately instrumented builds.
Warmup adds 10% of the timed iterations. Each sample launches a fresh process.
Wall times are in the CSV files. All runs reported zero cgroup throttling.

Captured with Rust 1.100.0, LLVM 23.1.5, protoc 35.1 and Python 3.12.14
on a shared AMD EPYC 9V74 host, CPU 4, thin LTO and one codegen unit. The
generated Rust sources matched across builds. SHA-256 for `codec_cases.rs`
was `1c5448b126cda2b626c1ca110e6fec3980245a7daa6daac07431ce6f871ca42f`
and for Prost's `cases.rs` it was
`c06e4de88697f943ea1fc46bb3493bdb0cbceb47083f78d98f153e0cbb164bda`.
