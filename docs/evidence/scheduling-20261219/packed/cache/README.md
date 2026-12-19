# Inline cache for generated 32-bit integers

**Disabled.** Keeping eight decoded values in the field allocation
removed the repeated decoding in the [direct view](../view/), but
the extra storage cases slowed small messages. Fixed int32 and uint32
singletons lost all eight blocks. Only shuffled uint32 improved among
the four targeted reads. None beat Prost.

[Trial](cache.patch) · [All 72 comparisons](cases.md) · [Fixed](packed.csv) ·
[Shuffled](shuffled.csv) · [Allocation requests](counts.csv) ·
[Multiple reads](visits.md) · [Samples](visits.csv)

| Full read | Before ns | Trial ns | Prost ns | Before/trial | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed int32, 1 | 28.7 | 44.2 | 22.5 | 0.66× | 0/8 |
| Fixed uint32, 1 | 28.0 | 43.2 | 22.1 | 0.64× | 0/8 |
| Fixed int32, 8 | 83.3 | 100.0 | 65.4 | 0.84× | 0/8 |
| Fixed uint32, 8 | 88.5 | 89.7 | 66.3 | 0.98× | 1/8 |
| Shuffled int32, 8 | 101.7 | 107.0 | 75.2 | 0.95× | 1/8 |
| Shuffled uint32, 8 | 102.8 | 95.2 | 73.0 | 1.07× | 8/8 |

CPU ns include parse and drop. By median paired time, 17/24 parses,
15/24 reads and 16/24 round trips slowed against the base. Twelve reads
trailed Prost 0.14.4. Across all six orders of the three builds, eight
visits to fixed int32 took 134.2 ns against 104.1 ns for Before. Shuffled
uint32 took 125.3 ns against 125.6 ns, winning only 4/6 blocks.

On 64-bit std builds the generated field keeps a one-word handle. Its
104-byte allocation can hold a single byte, a lazy cache for private
16–32 byte runs of up to eight values, or the ordinary representation.
Shared input stays on the ordinary path. The four targeted reads requested
104 bytes once instead of 136 bytes in two calls. First edit still needed
32 bytes. Normalizing a noncanonical payload can incur an extra shrink.
The public `Packed`, custom codecs and smaller targets keep the original
representation.

The trial at 33c02146 passed 89 storage tests, strict library Clippy,
regeneration of 13 modules and the alloc-only thumbv7em-none-eabi check.
The [replay](replay.sh) runs on one CPU from a detached worktree at
[ecf6fdfa](https://github.com/mingley/pure-protobuf/commit/ecf6fdfa24abab2c805ef4d3a816c98c2093a40a).
The multiple-read CSV uses `view` for the trial. [Hashes](binaries.sha256)

```sh
d=docs/evidence/scheduling-20261219/packed/cache
bash "$d/replay.sh"
python3 -B "$d/../view/visits.py" "$d"
```
