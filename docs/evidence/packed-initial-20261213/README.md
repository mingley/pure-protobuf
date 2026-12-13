# When does saving an allocation cost more CPU?

**PK-04aa · local dev-loop · December 13, 2026.** Keep the current
decoder. Counting terminators once before the loop saved a request and
32 bytes in 108 of [168 valid cases](allocations.json). The other 60
were unchanged. But **16 of 44 complete reads and 4 of 12 reads with a
push** took over 1% longer on at least one clock in both runs. The trial
also reserved space before rejecting a malformed first value.

Use these controls before trying another capacity hint. Run from the
repository root to check the saved data without rebuilding.

```sh
study=docs/evidence/packed-initial-20261213
python3 -B "$study/../packed-mask-20261213/check.py" --results "$study"
cargo test --locked -p pbrs --test repeated_storage packed_wide
cargo test --locked -p pbrs --doc PackedCodec
```

## Change one byte

Start with four `-1` IDs, each encoded in ten bytes, then eight `7` IDs.
The last byte of a ten-byte varint must be 0 or 1. Replace the first
value's last byte with 2. The continuation bits look identical.

Both builds return an error. Through the public `VarintI64::decode`
entry point, the [trial](trial.patch) requested 64 bytes for its empty
destination before detecting overflow. The existing decoder requested
zero. If the **third** value overflows, both keep the caller's original
value and the first two IDs. The [storage test](../../../tests/repeated_storage.rs)
checks the values and allocation counts. This exercises the low-level
codec directly. Generated parsing validates the payload before a lazy read.

Now restore the valid bytes and append one more `7` to the wire input.
The trial no longer saves a request. At 48 bytes the fourth ID ends
beyond the second 16-byte window, leaving a scalar tail. At 49 the trial
looks at three windows and sees too many terminators to predict growth.
It executes 61 extra instructions without changing storage.

## Equivalent generated operations

The [generated consumer](../packed-getter-20261213/getter.rs) parses the
same borrowed bytes, sums every ID, optionally pushes 99 and drops the
message. It checks values, re-encoding, the edit and rejection of a
truncated value before timing. The [input extension](../packed-mask-20261213/getter.patch)
varies the leading wide IDs while holding the payload at 48 bytes.

Each ratio is the median of 16 paired CPU comparisons on **CPU 4 / CPU 2**.
Above one favors the denominator. Prost 0.14.4 uses the faster linked
control per block and clock. The last column counts simulated instructions
per complete operation. The replay also prints elapsed ratios.

| Operation | Prost / current | Current / trial | Prost / trial | Current → trial instructions |
|---|---:|---:|---:|---:|
| Four wide, eight short | 0.79 / 0.80 | 1.12 / 1.12 | 0.90 / 0.90 | 2,298 → 2,083 |
| Same IDs, reversed | 0.85 / 0.86 | 0.98 / 0.99 | 0.84 / 0.86 | 1,988 → 2,029 |
| Two wide, 28 short | 1.16 / 1.15 | 0.99 / 0.99 | 1.15 / 1.15 | 2,328 → 2,369 |
| Four wide, nine short | 0.84 / 0.83 | 0.96 / 0.97 | 0.80 / 0.82 | 2,329 → 2,390 |
| Four wide, eight short, then push | 0.74 / 0.75 | 1.08 / 1.07 | 0.81 / 0.80 | 2,374 → 2,159 |
| 256 negative IDs | 1.31 / 1.28 | 0.99 / 1.01 | 1.31 / 1.30 | 25,930 → 25,934 |

The four-wide 48-byte read improved in all 32 CPU pairs. Its full
allocation count fell from five requests / 392 bytes to four / 360.
Prost used three / 224. With two wide IDs the trial kept five / 632,
avoiding the [earlier increase](../packed-mask-20261213/README.md).
On 256 negatives the earlier in-loop hint added 766 instructions.
The one-time check added four. Compare the [original](profiles/readnegative256/base-1000.svg)
and [trial](profiles/readnegative256/trial-1000.svg) profiles.

Both builds reached 3× Prost on CPU and elapsed time on both cores for
**2/44 reads** and **0/12 edits**. Both lost on 27 reads. The original
lost on nine edits and the trial on ten. The unchanged Prost controls
moved by more than 2% on seven reads in the first run and three in the
second. Small differences need another environment before attribution.

## Individual latency

Warm p50 / p99 in nanoseconds for the four-wide 48-byte case. Each cell
uses 16 blocks of 1,024 samples. Timer cost was 20 / 31 ns. The trial
reduced median latency but the read p99 moved in opposite directions.

| Operation and CPU | Current | Trial | Prost in current build | Prost in trial build |
|---|---:|---:|---:|---:|
| Read, 4 | 140 / 180 | 130 / 161 | 120 / 141 | 120 / 140 |
| Read, 2 | 140 / 190 | 130 / 200 | 111 / 200 | 120 / 180 |
| Read and push, 4 | 160 / 260 | 141 / 201 | 121 / 151 | 121 / 151 |
| Read and push, 2 | 160 / 270 | 150 / 231 | 121 / 210 | 121 / 210 |

## Why count terminators?

For a fresh vector of eight-byte integers, a first scalar push typically
grows to four slots and the fifth to eight. A bulk append of consecutive
one-byte or two-byte values can skip that second allocation. Guessing
eight up front can make such an append more expensive.

The trial considered 41–160 bytes. Every valid payload that long needs
at least five values. Existing capacity and larger fields keep the old
path. The check runs once, outside the decode loop.

- At 41–48 bytes, require exactly three ends in the first 32 bytes. The
  fourth value must finish after those bytes. Fewer than 16 bytes then
  remain, so the fifth value gets pushed individually. An earlier
  batch of five singles or eight pairs would already have put a fourth
  end inside those 32 bytes.
- At 49–160 bytes, require fewer than eight ends in the first 48 bytes.
  The fifth value starts by offset 40. Even a batch of pairs starting
  there would add four ends to the first four. Five singles would add
  five. Such a batch starting earlier also leaves at least eight ends,
  since each other value can occupy at most ten bytes.

These bounds assume well-formed values. They say nothing about the high
payload bits in a tenth byte. Check both the allocation and the overflow
case even when the mask is correct.

## Rebuild the comparison

The [build script](rebuild.sh) checks the runtime against
[`cb21150`](https://github.com/mingley/pure-protobuf/commit/cb211504ce0fba0ac5b98188fb05da76bbd8c32f).
Use a clone with that history, Linux x86-64, Rust 1.100.0, protoc 35.1,
GNU patch, Valgrind 3.24.0 and Python 3.12. The script uses a fresh
directory for both builds and applies the patch to an exported copy.
Choose a second allowed CPU below the highest one. We used CPU 2
on a shared AMD EPYC 9V74.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-initial-20261213"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
cd "$(mktemp -d)"
bash "$study/rebuild.sh" base
bash "$study/rebuild.sh" trial
python3 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3 -B "$study/../packed-mask-20261213/check.py" --capture 2
```

The [first capture](paired.csv.gz) and [longer repeat](long.csv.gz)
use separate binaries for timing and allocation counts. Both [first](paired.json)
and [second](long.json) runs recorded zero cgroup throttle events.
The [first](paired-tails.json.gz) and [second](long-tails.json.gz) latency
captures use the same builds. The [input owner check](owners.json)
still shares a 1,024-byte input and releases the 1,025- and 65,536-byte
inputs when the packed field is tiny. [Google conformance](conformance.json)
covers the retained decoder at `a52a5f8` through Edition 2023.

**Next experiment.** Try the first allocation only after decoding a
valid scalar, when the output already needs to grow. Compare
`readrear48` and `readrear49` against `readfront48` and `readtwo48`.
Require no new allocation on the overflowing first ID, no extra
requests on the [pair control](../packed-mask-20261213/README.md#a-push-can-hide-an-expensive-read)
and no extra per-value checks on the 256-negative case.
