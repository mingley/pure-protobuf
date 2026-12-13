# How a field name changes generated storage

**SB-08a · dev-loop · December 13, 2026** ·
[pbrs at `bcfe675`](https://github.com/mingley/pure-protobuf/tree/bcfe6750d1096a21daa2eb416f54b7c5652cf453)
and Prost 0.14.4 · [Practical guidance](../../benchmarks.md#can-a-field-rename-change-performance)

In a six-field message, renaming one field reduced the inline Rust value
from 64 to 24 bytes. It also added one heap request for 48 bytes on every
input tested, even when that field was absent. Both effects held for a
packed field and a repeated child. Timing depended on the workload.
**No case reached the 3× Prost CPU target.** This experiment changes only
the input schema and its accessors in a scratch build.

## What moved

The [input](fields.proto) uses six parent messages. Each has one tag 1
field and zero, five or six additional repeated `int64` fields.
The second build changes one name per parent. Tag numbers, types,
packing, declaration order, explicit JSON names and identifier lengths
stay fixed.

| Family | Original tag 1 name | Renamed | Values when present |
| --- | --- | --- | --- |
| `fixed` | `packed_fixed32` | `series_fixed32` | 16 packed words, 1 through 16 |
| `nested` | `repeated_nested_message` | `readings_nested_message` | 16 children with IDs 1 through 16 |

The [placement rules](../../upb.md#layout-specialization) keep both
original names inline on these shapes. Their replacements count toward
the threshold of six fields for a separate `Cold` allocation.
No parent has a singular scalar to trigger the sparse rule.

| Siblings | Where tag 1 lives before → after | pbrs inline bytes | Prost inline bytes | Change in pbrs allocation calls / requested bytes per read |
| ---: | --- | ---: | ---: | --- |
| 0 | inline → inline | 24 → 24 | 24 → 24 | 0 / 0 |
| 5 | inline → new `Cold` group with siblings | 64 → 24 | 144 → 144 | +1 / +48 on all three inputs |
| 6 | inline → existing `Cold` group | 32 → 24 | 168 → 168 | +1 / +56 with tag 1 alone, 0 / +8 when tag 2 is present |

`size_of` measures the inline value. Heap figures count successful
allocation and reallocation requests, including the full requested size
on growth. Neither measures live or peak memory. Prost's heap counts and
bytes stayed unchanged across the renames. For example, on `otherfixed5`
pbrs went from 3 calls and 160 bytes to 4 and 208. Prost used 1 call and
32 bytes in both builds. Combined generated module sizes were
184,647 → 187,905 bytes for pbrs and 3,199 → 3,199 for Prost.

## Decode and first read

[Each operation](read.rs) starts with the same byte slice, decodes a
fresh message, visits tag 1 and any tag 2 accessor, sums all populated
scalars and drops the message. `other` contains only tag 2 with values
3, 5, 7, 9. `both` contains both tags. No prefix means only tag 1.
The suffix is the number of sibling fields declared in the schema.

Ranges span four medians of paired process CPU times. A Prost/pbrs
ratio above 1 favors pbrs. The final column compares renamed pbrs with
original pbrs within the same block. A positive number means more CPU.

| Input | Prost/pbrs original | Prost/pbrs renamed | pbrs CPU change (%) |
| --- | ---: | ---: | ---: |
| `fixed0` | 1.291–1.325 | 1.296–1.305 | -0.14 to +0.82 |
| `fixed5` | 1.288–1.327 | 1.294–1.310 | -1.92 to +1.30 |
| `otherfixed5` | 0.566–0.581 | 0.649–0.657 | -12.45 to -8.24 |
| `bothfixed5` | 0.957–1.006 | 0.916–0.925 | -6.35 to -2.83 |
| `fixed6` | 1.401–1.470 | 1.372–1.419 | -0.32 to +3.03 |
| `otherfixed6` | 0.692–0.713 | 0.740–0.764 | -6.02 to -3.85 |
| `bothfixed6` | 0.894–0.911 | 0.965–0.977 | -8.16 to -7.29 |
| `nested0` | 0.847–0.929 | 0.869–0.905 | -2.58 to -0.47 |
| `nested5` | 0.931–0.989 | 0.881–0.911 | +1.12 to +3.57 |
| `othernested5` | 0.562–0.624 | 0.635–0.645 | -7.98 to -1.29 |
| `bothnested5` | 0.831–0.903 | 0.850–0.864 | -2.17 to -1.03 |
| `nested6` | 0.937–0.998 | 0.905–0.925 | +3.01 to +4.71 |
| `othernested6` | 0.678–0.732 | 0.712–0.725 | -2.82 to -1.23 |
| `bothnested6` | 0.826–0.938 | 0.883–0.912 | -2.97 to +2.00 |

The additional allocation did not predict elapsed time. On `otherfixed5`
the renamed build used 1,192 vs 1,047 simulated instructions but less CPU
in all four comparisons. On `nested6` it used 3,878 vs 3,686 instructions
and more CPU. The p99 direction changed between runs. For `nested6` the
default link measured p50/p99 of 241/371 → 250/301 ns on CPU 4 and
241/251 → 250/261 ns on CPU 2. Empty timer controls were 20/31 ns.

**Limits.** All six messages share an executable. A rename also changes
generated symbols and can affect compiler decisions and code layout.
Even Prost's `bothfixed5` instruction estimate fell 8.94% while its
allocation counts stayed fixed. The timing shifts cannot be attributed
solely to field placement. The samples cover valid messages, one host
and one workload per row. They do not qualify the kernel, RPCs,
unread fields, unknowns or general codec performance.

**Next test.** Try a placement rule based on field type and count alone.
Check both spellings, TestAllTypes and unrelated application schemas.
Keep sparse and mixed reads, unknown-field round trips, generated size,
retained memory, allocation counts and tails in the comparison. A smaller
inline value by itself is insufficient to select a default.

## Replay

From the repository root, replay every paired block, allocation check and
p50/p99 using Python 3.10+ and the standard library. The second command
independently checks the descriptor differences, ordered values and
exact bytes with `protoc` 35.1 and Google's `protobuf==7.35.1`.

```bash
d="$PWD/docs/evidence/field-names-20261213"
python3 -B "$d/check.py"
for backend in python upb; do
  PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$d/peers.py"
done
```

To capture new data, use a fresh directory on Linux with the pinned
revision available locally. This host used AMD EPYC 9V74, x86-64,
Rust 1.100.0, the system allocator, GNU utilities, rust-lld and
Valgrind 3.24.0. Select a second logical CPU below the highest allowed
one. This example repeats on CPU 2.

```bash
d="$PWD/docs/evidence/field-names-20261213"
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  export CARGO_TARGET_DIR="$scratch/target"
  bash "$d/build.sh"
  REPEAT_CPU=2 bash "$d/capture.sh"
  python3 -B "$d/check.py" --data "$scratch"
  for backend in python upb; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$d/peers.py" "$scratch"
  done
)
```

- [Build](build.sh) uses the locked [proof consumer](../../../tests/proof/codec_benchmark/)
  twice at the same path. Each variant uses the default link and a second
  link shuffling `.text.*` with seed 73. The eight executables check both
  encodings, cross-decode, checksums and sizes before capture.
  [layout.json](layout.json) records sizes, input bytes and SHA-256 hashes.
- [Capture](capture.sh) alternates peers and variants across 16 blocks
  after 2,048 warmups per process. CPU 4 runs 10,000 operations with
  populated children and 50,000 otherwise. CPU 2 quadruples the window.
  Those two factors vary together. CPU and elapsed time come from the
  same windows. CSV `new` and latency `trial` both mean renamed.
- The counting build repeats 2,000 operations twice. Independent
  Callgrind traces subtract 500 from 1,000 iterations in the timing builds
  to remove fixed work. All 112 allocator call counts agreed. Instruction
  estimates use the same difference inside `packed_window`.
- [Replay](check.py) checks executable identities across captures, paired
  cells, counts and iterations. Each tail distribution pools 16 blocks
  of 1,024 individually timed operations per peer, build and CPU. Samples
  are sorted within blocks and include timer cost. Raw captures live in
  [normal](normal/) and [shuffled](shuffled/).
