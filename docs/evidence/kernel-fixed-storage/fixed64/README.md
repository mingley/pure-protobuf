# Which part of a fixed64 write still costs time?

**Keep the current writer.** Six alternative loops each lost all 12 paired CPU comparisons on 256 fixed64 values. The next experiment should measure a typed array through parsing, reads, edits and serialization. The read-only controls below suggest it could help.

This local diagnostic used `ee944ee9643b57af38020c7d9d5afebb8cc7d3cf` and the public Google-generated `Batch.longs` field. Each measured call produced a fresh 2,051-byte output. The [earlier C upb comparison](../../kernel-packed-writes/README.md) measured different runs. This diagnostic has no C arm.

## Where to look next

In the first binary, the public `serialize()` call took 169.7 CPU ns. The [probe](probe.rs) also isolated the body loop using prebuilt vectors with identical values. Only the public call traverses the whole generated message. The table shows median CPU ns per write and the median of the paired differences from the row above.

| Input prepared before timing | CPU ns | Saved ns | Faster blocks |
| --- | ---: | ---: | ---: |
| Current writer on 16-byte tagged slots | 146.2 | — | — |
| Untagged words padded to the same stride | 109.5 | 34.4 | 12/12 |
| Contiguous 8-byte words | 79.7 | 30.9 | 11/12 |
| Little-endian payload copied after the header | 56.1 | 24.0 | 12/12 |
| Entire pre-encoded message copied | 48.9 | 7.5 | 12/12 |

The first change also removes dispatch, so 34.4 ns cannot be assigned solely to checking a tag. Halving the stride helped in 11 blocks. The pre-encoded rows omit preparation, storage and invalidation costs. None establishes a production speedup.

## Why stop tuning pairs?

[Each build](variants.py) compared its own copy of the current slot loop with one candidate. The baseline varied from 146.2 to 192.5 ns across binaries. Compare within rows.

| Loop | Current CPU ns | Trial CPU ns |
| --- | ---: | ---: |
| [Pair words into u128 and chain the tail](pairs.rs) | 146.2 | 762.0 |
| Append the tail separately | 150.4 | 630.1 |
| Index pairs directly | 146.9 | 663.8 |
| Flatten two byte arrays | 147.2 | 298.6 |
| Extend the buffer per pair | 187.2 | 301.6 |
| Extend per word | 192.5 | 276.3 |

[Raw samples](results.json) include executable hashes. Each process warmed up for 8,192 calls and measured 30,000 calls with the process CPU clock. Six shuffled orders each ran forwards and backwards on CPU 2 of a shared Linux x86-64 AMD EPYC 9V74. The cgroup throttle count stayed unchanged. This screen omits wall-clock tails, instruction counts and retained memory.

## Replay

Run from the repository root with Python 3, Rust 1.100.0, protoc 35.1 and the [offline dependencies](../../kernel-packed/README.md#replay). The first command needs only Python. Verification checks canonical output at 16 lengths and the allocation counts of the first two variants. The final command is an extra control for fresh and reused buffers at 128, 256 and 257 words. Its results are outside the tables.

```sh
d=docs/evidence/kernel-fixed-storage/fixed64
python3 -B "$d/report.py" "$d/results.json"
bash "$d/replay.sh" --verify
CPU=2 bash "$d/replay.sh" --measure
CPU=2 bash "$d/replay.sh" --controls
```
