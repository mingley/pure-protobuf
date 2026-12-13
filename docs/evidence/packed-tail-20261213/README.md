# Can a short batch speed up packed int64 reads?

**PK-04ac · December 13, 2026.** Keep the decoder at
[`06c03fe`](https://github.com/mingley/pure-protobuf/commit/06c03fe8afb7c498595bdebb94343e0ba8e2d3b4).
Appending the final one-byte IDs together saved 64 bytes on just
**8 of 168** reads and edits. It helped a 48-byte read, which still
lost to Prost. Both experiments slowed other reads on two CPUs.
The [public test](../../../tests/repeated_storage.rs) now checks the cost
of editing a decoded list when the caller supplied the storage.

## Quick checks

Run from the repository root. The Python reports use the saved results
and require only the standard library.

```sh
study=docs/evidence/packed-tail-20261213
python3 -B "$study/compare_tail.py"
python3 -B "$study/loop_cost.py"
cargo test --locked -p pbrs --test repeated_storage packed_wide
```

### Why count the next push?

Give `VarintI64::decode` a vector with five slots. Decode four ten-byte
IDs followed by seven one-byte IDs. A [direct batch](direct.patch)
grew the vector straight to eleven slots, requesting 88 bytes. The
next push needed 22 slots, another 176 bytes. That totals **264 bytes**.
Pushing one ID at a time requested ten and then twenty slots, **240
bytes** in all, with space left for the edit. These are cumulative
allocator requests, including the new layout on each reallocation.
The caller has already paid for the original five slots.

Run `packed_wide_tail_keeps_room_for_an_edit_in_caller_storage` to check
six capacities, one to fifteen trailing IDs and both complete and
truncated input. It compares requests, bytes and values with individual
pushes before and after an edit. On error the direct codec can leave
a valid prefix. See the [rollback example](../../../src/packed.rs).

For a generated-message check, install `protobuf==7.35.1` in a Python
3.12 environment with upb and put protoc 35.1 on `PATH`. Run
`python3 -B docs/evidence/packed-tail-20261213/check_peers.py`.
The [Python script](check_peers.py) and [Rust consumer](../packed-prefix-20261213/peer.rs)
use Google's `TestAllTypesProto3`. Both `parse` and `parse_bytes`
rebuilt each of 15 inputs and changed the last ID to -1. They agreed
with protoc and Python upb on the resulting bytes. All rejected a final
incomplete ID even with a valid field immediately following. The
shipping code and both timed trials passed. The [Google suite](conformance.json)
ran on the unchanged runtime at the [test commit](https://github.com/mingley/pure-protobuf/commit/f77db4c1e9d05b8f8887c734cfe92b55b54f404c)
through Edition 2023.

## What changed at 46 bytes?

Start with four `-1` values and fill the rest with `7`. After the
first 30 bytes, a [45-byte payload](profiles/readrear45/base-1000.svg)
has 15 bytes left. The fourth wide ID must go through the scalar
decoder. At [46 bytes](profiles/readrear46/base-1000.svg), a complete
16-byte window lets the bulk decoder consume that fourth ID. Only
six one-byte values remain.

Both trials checked the high bits in the final window to prove the
remaining values were complete and one byte each. They preserved the
capacity left by individual pushes. One [placed the batch directly](trial.patch)
after the loop. The other [called a helper](outlined.patch) only when
the first remaining byte was small enough. Mixed and incomplete tails
went to the existing decoder.

Across 40–81 payload bytes in both orders, only the 46–49 byte reads
with wide IDs first and their edits saved a request. By 56 bytes the
fifth wide ID already required growth. In a [48-byte read](profiles/readrear48/base-1000.svg)
or read and push, the current decoder requested 392 bytes in five
calls. Both trials requested 328 in four. Prost needed 224 in three.
No case increased in the [inline](trial/allocations.json) or
[helper](outlined/allocations.json) sweep. In separate [shared-input checks](../packed-share-20261213/ownership.rs)
with a single ID, pbrs retained the 1,024-byte input through the first
read and released the 1,025- and 65,536-byte inputs on parse. Prost
released all three on parse. The [inline](trial/owners.json) and
[helper](outlined/owners.json) trials preserved that behavior.

## Where the time went

The [generated consumer](../packed-getter-20261213/getter.rs) with
[extra cases](../packed-mask-20261213/getter.patch) checks values,
serialization, edits and invalid input before timing. For each full
read both peers parse the same input with matching ownership, sum all
IDs and drop the message. Edits push 99 before the drop. Parse-only and cached
reads are controls. The [inline](trial/paired.csv.gz) and
[helper](outlined/paired.csv.gz) runs alternate order over 16 paired
blocks. The repeats on CPU 2 use four times the iterations.

Each time cell is the median CPU time ratio on CPU 4 / CPU 2. **Above
one favors the denominator.** Use the faster linked Prost 0.14.4
per block and clock. The last column estimates Callgrind instructions
per complete operation by differencing 500 and 1,000 iterations.
A separate build counts allocations.

| Operation | Current / inline | Current / helper | Prost / inline | Prost / helper | Instructions for current / inline / helper |
|---|---:|---:|---:|---:|---:|
| 45 bytes | 1.001 / 1.023 | 0.982 / 0.991 | 0.724 / 0.745 | 0.723 / 0.734 | 2,265 / 2,282 / 2,274 |
| 46 bytes | 1.093 / 1.139 | 1.096 / 1.097 | 0.829 / 0.861 | 0.844 / 0.848 | 2,254 / 2,022 / 2,052 |
| 48 bytes | 1.177 / 1.163 | 1.087 / 1.110 | 0.922 / 0.931 | 0.874 / 0.878 | 2,298 / 2,025 / 2,055 |
| 49 bytes | 1.174 / 1.141 | 1.106 / 1.100 | 0.944 / 0.938 | 0.911 / 0.896 | 2,329 / 2,049 / 2,079 |
| 48 bytes, reversed | 1.000 / 0.997 | 1.001 / 1.008 | 0.853 / 0.857 | 0.868 / 0.879 | 1,988 / 2,006 / 1,998 |
| 256 ten-byte IDs | 0.986 / 0.987 | 0.992 / 0.994 | 1.346 / 1.352 | 1.276 / 1.273 | 25,930 / 26,199 / 26,193 |
| 256 nine-byte IDs | 0.982 / 0.984 | 0.934 / 0.932 | 0.855 / 0.876 | 0.811 / 0.797 | 37,965 / 38,489 / 38,228 |
| 16 mixed IDs, borrowed input | 0.904 / 0.924 | 0.993 / 0.998 | 0.699 / 0.750 | 0.802 / 0.803 | 2,688 / 2,711 / 2,705 |
| 48 bytes, then push | 1.118 / 1.144 | 1.106 / 1.132 | 0.791 / 0.819 | 0.804 / 0.819 | 2,374 / 2,101 / 2,131 |

In each comparison, the current decoder and the trial reached 3× on
both CPU and elapsed time in both runs for **2/48 full reads** (256
one-byte or two-byte IDs) and **0/19 edits**. They lost to Prost on
at least one clock in each run for 31 reads and 16 edits. These are
generated Rust binding measurements on one shared AMD EPYC 9V74.

- The inline change slowed three full reads by over 1% twice. Those
  were 16 mixed IDs from a borrowed slice and 256 nine- or ten-byte IDs.
- The helper slowed four full reads twice, including 256 nine-byte IDs.
  It also slowed two controls. Neither trial repeatedly slowed an edit
  by over 1%. The unchanged Prost controls shifted by over 2% for
  10 and 3 reads in the inline runs, 20 and 15 in the helper runs.
  No CPU throttling was recorded. Small timing differences remain noisy.

### Latency for four wide and eight short IDs

Warm p50 / p99 in nanoseconds, 16 blocks of 1,024 individual samples
per cell. Includes timer overhead of 20 / 31 ns. See the inline samples
on [CPU 4](trial/paired-tails.json.gz) and [CPU 2](trial/long-tails.json.gz)
and the helper samples on [CPU 4](outlined/paired-tails.json.gz)
and [CPU 2](outlined/long-tails.json.gz).

| Operation, trial, CPU | Current | Trial | Prost in current build | Prost in trial build |
|---|---:|---:|---:|---:|
| Read, inline, 4 | 140 / 170 | 130 / 150 | 120 / 151 | 120 / 131 |
| Read, inline, 2 | 140 / 170 | 130 / 150 | 120 / 140 | 120 / 200 |
| Read, helper, 4 | 140 / 171 | 130 / 160 | 120 / 140 | 120 / 131 |
| Read, helper, 2 | 140 / 171 | 130 / 231 | 120 / 140 | 120 / 150 |
| Read and push, inline, 4 | 151 / 191 | 140 / 170 | 121 / 161 | 121 / 151 |
| Read and push, inline, 2 | 160 / 190 | 140 / 200 | 121 / 180 | 121 / 151 |
| Read and push, helper, 4 | 151 / 201 | 140 / 170 | 121 / 160 | 120 / 200 |
| Read and push, helper, 2 | 151 / 190 | 140 / 210 | 121 / 210 | 121 / 151 |

## Why long inputs matter

Even the helper changed the machine code for [256 negative IDs](profiles/readnegative256/outlined-1000.svg).
After pushing a wide value with space left in the vector, the original
loop compares the remaining length and branches back if at least 16
bytes remain. Both trials add an unconditional jump to that comparison.
The [instruction counts](loop_cost.json) agree with that extra work.
Going from 32 to 512 ten-byte IDs, the helper's overhead grew from
37 to 521 instructions. The final ID is still ten bytes in both cases.

Next, try the batch in [`PackedCodec::decode`](../../../src/packed.rs)
after the call to `bulk_decode_varints`. Leave the bulk function unchanged.
First check 32, 256 and 512 nine- and ten-byte IDs and the edit test.
Only repeat the full matrix if the per-ID overhead disappears. Include
short and split fields since changing the caller can affect inlining.

## Rebuild

Use a clone with the pinned history, Linux x86-64, Rust 1.100.0,
protoc 35.1, Python 3.12, GNU patch and Valgrind 3.24.0. Choose an
allowed repeat CPU below the highest allowed one. Run the [build](rebuild.sh)
from a fresh directory as shown. Each variant starts from the same source.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-tail-20261213"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
cd "$(mktemp -d)"
bash "$study/rebuild.sh" base
for variant in trial outlined
do
    bash "$study/rebuild.sh" "$variant"
    (
        cd "$variant"
        python3 -B "$study/../packed-getter-20261213/sweep.py" --capture
        python3 -B "$study/compare_tail.py" --capture 2
    )
done
python3 -B "$study/loop_cost.py" --capture
```

To check the branch after the store, compare `base.time`,
`trial/trial.time` and `outlined/trial.time` with
`objdump -d -C -Mintel`. Find the `bulk_decode_varints` instance for
`VarintI64` and follow the path that pushes without reallocating.
