# When should a packed read grow its buffer?

**PK-04ab · local dev-loop · December 13, 2026.** Keep the decoder at
[`44dc4d2`](https://github.com/mingley/pure-protobuf/commit/44dc4d21f7f850fc46866a444c09c4c57ff9104a).
Waiting for a valid ID before choosing the initial capacity helped the
48- and 49-byte inputs. But the trial lost more than 1% on **8 of 44
complete reads** and **3 of 12 edits** in both runs. One of three other
controls also crossed that limit. The [patch](trial.patch) is an experiment.

**If you decode packed payloads directly**, reuse your `Vec`. Keep its
length before appending and truncate to that length on error. If you no
longer need the earlier values, `clear()` keeps the allocation for the
next run. The [runnable example](../../../src/packed.rs) shows rollback.
Generated messages validate the payload before a lazy read.

## Reproduce the decision

Run these from the repository root. The Python command checks the saved
batches, timing samples and allocation counts without rebuilding.

```sh
study=docs/evidence/packed-growth-20261213
python3 -B docs/evidence/packed-mask-20261213/check.py --results "$study"
cargo test --locked -p pbrs --test repeated_storage packed_wide
```

The new [storage test](../../../tests/repeated_storage.rs) calls
`VarintI64::decode` with five ten-byte IDs. Change the last byte of
each ID in turn from 1 to 2. Every continuation bit stays the same, but
the selected ID overflows. Also try every truncation inside the fifth ID.

- A bad first ID in this short payload leaves the destination empty
  without an allocation. One to four valid IDs need at most one
  32-byte request. The prefix must remain readable in order.
- With four good IDs and a bad fifth, the [earlier hint](../packed-initial-20261213/trial.patch)
  requested 64 bytes. Both the shipping decoder and this trial pass.
  Run `packed_wide_growth_uses_only_the_valid_prefix` to isolate the check.

The [test commit](https://github.com/mingley/pure-protobuf/commit/9d71160f72c14e59fb458d51e2838f8d15d7f3e9)
passed [Google conformance](conformance.json) through Edition 2023.
It keeps the original runtime.

## Why one byte changes the result

A new `Vec<i64>` normally grows to four slots on its first scalar push
and eight on its fifth. A [batch can skip eight](../packed-mask-20261213/README.md).
The trial checks for four more individual pushes only when a scalar
has decoded and the empty vector needs storage. It recognizes ten-byte
IDs in 16-byte windows and single-byte IDs in the shorter scalar tail.

Start with four `-1` values and fill the rest with `7`. After three
wide IDs the decoder has consumed 30 bytes. At **45 bytes**, 15 remain,
so the fourth wide ID enters the scalar tail. The trial cannot confirm
its width there. At **46 bytes**, the remaining 16 bytes expose all
nine continuation bits and a valid tenth byte. The first short ID now
proves the fifth push will happen. At 41 and 45 bytes, both runs paid
for the check without saving a request. The 41-byte case lost all 32
paired CPU comparisons. The 45-byte case lost 31.

| Payload | Current requests / bytes | Trial | Prost 0.14.4 |
|---|---:|---:|---:|
| 45 bytes | 5 / 392 | 5 / 392 | 3 / 224 |
| 46 bytes | 5 / 392 | 4 / 360 | 3 / 224 |
| 48 bytes | 5 / 392 | 4 / 360 | 3 / 224 |
| 49 bytes | 5 / 400 | 4 / 368 | 3 / 224 |

These counts include parsing and the complete read. Reallocation counts
the new layout. Across the [168 read and edit cases](allocations.json)
from 40 to 81 bytes, 66 saved one request and 32 bytes. None increased.
The [shared input checks](owners.json) reproduced the same retention
at 1,024, 1,025 and 65,536 bytes in both builds.

## Performance against Prost

The [generated consumer](../packed-getter-20261213/getter.rs) checks
decoded values, re-encoding, edits and truncation on the same input for
both peers. A timed read parses borrowed bytes, sums every ID and drops
the message. Edits also push 99. The [extra shapes](../packed-mask-20261213/getter.patch)
change the number of leading wide IDs at a fixed payload length.

Each cell shows median paired CPU time ratios on CPU 4 / CPU 2.
Above one favors the denominator. Each run alternated order across
16 blocks. The second used four times the iterations. Use the faster
linked Prost per block and clock. Instructions are simulated per full
operation in the timing build. A separate build counts allocations.

| Operation | Prost / current | Current / trial | Prost / trial | Current → trial instructions |
|---|---:|---:|---:|---:|
| Four wide, eight short | 0.796 / 0.805 | 1.099 / 1.087 | 0.869 / 0.882 | 2,298 → 2,109 |
| Same IDs, reversed | 0.869 / 0.877 | 0.990 / 0.995 | 0.867 / 0.872 | 1,988 → 2,024 |
| Two wide, 28 short | 1.153 / 1.146 | 0.984 / 0.995 | 1.140 / 1.144 | 2,328 → 2,378 |
| Four wide, nine short | 0.832 / 0.824 | 1.086 / 1.107 | 0.914 / 0.908 | 2,329 → 2,140 |
| Four wide, eight short, then push | 0.731 / 0.746 | 1.074 / 1.090 | 0.793 / 0.806 | 2,374 → 2,185 |
| 256 negative IDs | 1.271 / 1.260 | 1.056 / 1.053 | 1.339 / 1.333 | 25,930 → 25,965 |

Both builds met 3× on CPU and elapsed time across both CPUs on
**2/44 reads and 0/12 edits**. The two wins were 256 one-byte IDs
and 256 two-byte IDs. Both builds lost to Prost on 27 reads.
The shipping build lost nine edits and the trial lost ten. At least
one clock showed a loss in each run for each case counted as a loss.
The unchanged Prost controls shifted over 2% on 16 and 13 reads.
Treat small changes with care. The [first run](paired.json) and
[repeat](long.json) recorded no CPU throttling.

### Individual latency

Warm p50 / p99 in nanoseconds for four wide and eight short IDs.
Each cell includes 16 blocks of 1,024 samples, including timer overhead
of 20 / 31 ns. [CPU 4 samples](paired-tails.json.gz) · [CPU 2 samples](long-tails.json.gz)

| Operation and CPU | Current | Trial | Prost in current build | Prost in trial build |
|---|---:|---:|---:|---:|
| Read, 4 | 140 / 181 | 130 / 160 | 120 / 131 | 120 / 140 |
| Read, 2 | 140 / 180 | 130 / 160 | 120 / 170 | 120 / 131 |
| Read and push, 4 | 160 / 271 | 141 / 241 | 130 / 220 | 121 / 221 |
| Read and push, 2 | 151 / 261 | 141 / 190 | 130 / 210 | 130 / 210 |

## Next experiment

Treat the short tail separately. Try appending a proven run of one-byte
values in a single batch once fewer than 16 bytes remain. First check
the 45/46 boundary and a final truncated value. Verify allocation
calls and total requested bytes both before and after a push. Compare
[48](profiles/readrear48/base-1000.svg) and [49](profiles/readrear49/base-1000.svg)
with [two wide IDs](profiles/readtwo48/base-1000.svg) and
[256 negative IDs](profiles/readnegative256/base-1000.svg).
Keep the first-growth code unchanged to isolate the result.

## Rebuild both consumers

Use Linux x86-64, Rust 1.100.0, protoc 35.1, Valgrind 3.24.0, Python
3.12 and a clone with the pinned history. The [build script](rebuild.sh)
exports the source into a fresh directory. Choose a second allowed CPU
below the highest allowed one. This run used CPU 2 on a shared AMD EPYC 9V74.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-growth-20261213"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
cd "$(mktemp -d)"
bash "$study/rebuild.sh" base
bash "$study/rebuild.sh" trial
python3 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3 -B "$study/../packed-mask-20261213/check.py" --capture 2
```

The [paired batches](paired.csv.gz) include CPU, elapsed, allocation
and Callgrind samples. The [long repeat](long.csv.gz) repeats CPU and
elapsed timing. Results concern generated Rust bindings only.
