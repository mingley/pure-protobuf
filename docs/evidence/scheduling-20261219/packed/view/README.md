# Direct reads of short packed fields

**Disabled.** [Generated getters](view.patch) can iterate a verified
16–32 byte run of up to eight int32 or uint32 values without allocating
a vector. A second traversal decodes the same bytes again. This helps a
single read, but hurts consumers who revisit the field.

[All 72 cases](cases.md) · [Fixed](packed.csv) · [Shuffled](shuffled.csv) ·
[Allocation requests](counts.csv) · [Repeated visits](visits.md) · [Samples](visits.csv)

CPU ns including parse and drop. Each ratio is the median of eight
paired times divided by the trial time. Greater than 1 favors the trial.

| Full read | Before | Trial | Prost 0.14.4 | Before/trial | Wins | Prost/trial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed int32, 8 | 83.4 | 56.2 | 62.7 | 1.49 | 8/8 | 1.13 |
| Fixed uint32, 8 | 89.6 | 51.8 | 59.8 | 1.74 | 8/8 | 1.16 |
| Shuffled int32, 8 | 98.4 | 57.8 | 74.0 | 1.71 | 8/8 | 1.27 |
| Shuffled uint32, 8 | 103.2 | 53.4 | 66.0 | 1.89 | 8/8 | 1.24 |
| Fixed int32, 1 | 28.4 | 30.7 | 22.1 | 0.91 | 0/8 | 0.71 |
| Fixed uint32, 1 | 27.7 | 32.0 | 21.6 | 0.86 | 0/8 | 0.68 |
| Fixed int32, 256 | 830.8 | 869.4 | 913.8 | 0.95 | 0/8 | 1.05 |

Of 24 inputs, 14 full reads, 10 parses and five round trips slowed
relative to the original. Seven reads lost all eight blocks. Eight reads
still trailed Prost. Both singletons bypass the special case. Check
dispatch overhead and link layout before attributing those losses.

On the four targets, full reads dropped from two requests for 136 bytes
to one for 104. Prost requested 48 bytes in two calls. First edit of an
eight-value field still needed a 32-byte vector. Direct `Packed` retains
its existing behavior. On x86-64 `Packed`, `RepeatedView`, `RepeatedIter`
and `RepeatedMut` stayed at 8, 32, 40 and 48 bytes respectively.

The second test parses once and repeats the generated read 1, 2 or 8
times, in all six orders of the three builds. At two visits the trial
still beat the original in 24/24 pairs, but trailed Prost for fixed
uint32 in all six. At eight visits it lost every pair to both peers,
taking 1.61–2.10× as long as the original.

## Replay

From the repository root on the [same host class](../../README.md),
use the pinned toolchain and protoc. The scripts create a detached
worktree at [c4073632](https://github.com/mingley/pure-protobuf/commit/c4073632b1ab3c4048c5d418a873fbd1c8577e0f)
and print its output directory. Use that directory for the second command.
[Main binaries](binaries.sha256) · [Repeated-visit binaries](visits.sha256)

```sh
data=docs/evidence/scheduling-20261219/packed/view
bash "$data/replay.sh"
bash "$data/visits.sh" "$run"
python3 -B "$data/visits.py" "$run"
```

The trial passed 87 repeated-storage tests, strict library Clippy,
regeneration and an alloc-only build for thumbv7em-none-eabi. No change
to generated output or the runtime ships from this experiment.
