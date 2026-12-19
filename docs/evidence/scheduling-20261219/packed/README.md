# Short packed reads

The [later uint32 study](starts/) compares two longer mixed-window decoders
with 72 standard cases and separate uniform-width controls.

**Keep all three trials disabled.** The [32-bit trial](lane.patch) improved
the four targeted full reads in 8/8 blocks. It lost to Prost on those
inputs and slowed two 256-value controls. It also changed vector growth
after direct decoding.

A clear high bit ends a protobuf varint. Following
[Masked VByte](https://arxiv.org/abs/1503.07387), the trial uses the mask
of continuation bits to locate each end. For fresh runs of 16–32 bytes,
it reserves from the same mask. Mixed widths need only the low 32 bits.
It shifts the final word to keep every load inside the input.

A [separate generated-view experiment](view/) beat Prost on all four
one-pass targets but lost on every eight-pass comparison. An
[inline cache](cache/) removed the extra vector allocation, but slowed
both singleton controls and 15 of 24 full reads.

## Eight-block comparison

The [fixed](packed.csv) and [shuffled](shuffled.csv) results cover all 72
combinations of input and operation. Both pbrs builds requested the same
allocation counts and bytes in every case. Full-read CPU times are medians
in ns. Ratios are medians of paired CPU times divided by the trial time.
Larger than 1 favors the trial. Wins count blocks faster than the base.

| Full read | Base | Trial | Prost | Base/trial | Wins | Prost/trial |
|---|---:|---:|---:|---:|---:|---:|
| Fixed uint32, 8 | 90.2 | 84.2 | 64.4 | 1.077 | 8/8 | 0.769 |
| Fixed int32, 8 | 84.5 | 77.8 | 64.3 | 1.100 | 8/8 | 0.825 |
| Shuffled uint32, 8 | 103.7 | 73.7 | 70.5 | 1.388 | 8/8 | 0.960 |
| Shuffled int32, 8 | 99.4 | 78.2 | 74.1 | 1.272 | 8/8 | 0.951 |
| packed_256 | 223.2 | 232.8 | 699.4 | 0.964 | 1/8 | 2.994 |
| Shuffled wide, 256 | 2,562.9 | 2,651.0 | 2,339.5 | 0.969 | 0/8 | 0.877 |

The trial had slower paired medians on 5/24 full reads, 7/24 parses and
11/24 round trips against the base. It trailed Prost on 12/24 full reads.
The four targets requested 136 bytes in two calls for pbrs and 48 bytes
in two calls for Prost. The 256-value controls bypass the new short-run
decoder. The source of their regressions remains unresolved.

## Preliminary trials

[Six-block screens](screens.csv) tried every process order once. These
used Prost in the base executable. The eight-block comparison used Prost
in the trial executable, as specified by the standard driver. The screens
overstated the lead on shuffled inputs. The [standalone diagnostics](direct.csv)
time the extracted reservation, decoder and sum over 128 generated payloads
per shape. These wall times help locate width-specific costs. They exclude
parsing and lazy storage.

- [Fresh](fresh.patch) decoded every short integer run from a padded copy.
  Sixteen two-byte uint32 values went from 30.8 to 56.6 ns in isolation.
- [Mixed](mixed.patch) kept grouped decoding unless a one-byte value and a
  three-byte or wider value occurred together. Fixed uint32 at eight values
  slowed from 80.2 to 86.1 ns end to end, with one faster block of six.
- [Lane](lane.patch) restricted the change to 32-bit integers and removed
  the padded copy. Its fixed and shuffled gains warranted the full run above.

## Edits and replay

The [growth check](growth.rs) decodes into a fresh public vector and pushes
four more values. The five entries give capacities in uint32 slots, starting
immediately after decode. The first input needs a larger vector on edit two.

| Input | Base | Lane |
|---|---|---|
| u32::MAX, u32::MAX, 1 << 21, 1, 1 | 8 8 8 8 16 | 6 6 12 12 12 |
| 17 ones | 32 32 32 32 32 | 20 20 20 20 40 |
| 24 copies of 127 | 32 32 32 32 32 | 27 27 27 27 54 |
| 9 copies of 128 | 16 16 16 16 16 | 11 11 11 22 22 |
| 10 copies of 16384 | 10 20 20 20 20 | 12 12 12 24 24 |

Run from this folder in a Linux checkout containing base
`81f6bf09dc4cdba57555f91159168395e1c0cc71`. The [script](replay.sh)
creates a temporary worktree and prints its location. Use an available
CPU and share `PBRS_BENCH_LOCK` with other benchmark jobs.

```bash
CORE=3 bash replay.sh
bash replay.sh growth
CORE=3 bash replay.sh screens
```

The last command replays the preliminary end-to-end reads. The host was a
shared AMD EPYC 9V74 running Rust 1.100.0, protoc 35.1 and Prost 0.14.4.
The release profile used ThinLTO and one codegen unit. Rebuilding both
base binaries after cleaning the packages matched the original hashes.
The lane trial passed 450 tests including a 500,000-input differential
campaign, focused Miri, Clippy and the thumbv7em-none-eabi check.
