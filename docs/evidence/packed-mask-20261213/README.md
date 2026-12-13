# Why a packed field's first 16 bytes can mislead the decoder

**PK-04z · local dev-loop · December 13, 2026.** Keep the [existing decoder](../../../src/wire.rs).
With four wide IDs first, a trial removed one allocation and won all 32
paired CPU comparisons. Reversing the same IDs made it slower in both
runs. The crate includes neither experimental patch.

**If you benchmark generated Rust**, include the first read and try an
edit before and after it. Parsing can defer allocation until the
first read, and a later push can hide earlier growth. Keep the field order your application
requires. [Choosing an integer type for signed deltas](../../benchmarks.md#choose-a-packed-integer-type-for-signed-deltas)
also affects wire size.

## Check the saved comparisons

These commands use Python 3.12 and the local files. No build is needed.

```sh
study=docs/evidence/packed-mask-20261213
python3 -B "$study/prefix.py"
python3 -B "$study/check.py"
```

### Same first 20 bytes, different growth

The [generated consumer](getter.patch) reads a packed `int64` field. Each
`-1` uses ten bytes, `7` uses one. The first two rows have the same IDs
in opposite orders. The next row shares its first 20 bytes with the second.
The decoder gets the same continuation mask from the first 16 bytes in
both wide-first cases.

Each cell counts requests / cumulative bytes during a fresh parse,
complete read and drop, including the new size on each reallocation.
[The full table](prefix.json) also covers one and three wide IDs first
and repeats each of the five layouts with a push of 99 after the read.

| 48 payload bytes | Current | First mask | Extra samples | Prost 0.14.4 |
| --- | ---: | ---: | ---: | ---: |
| Eight short, four wide | 4 / 360 | 4 / 360 | 4 / 360 | 3 / 224 |
| Four wide, eight short | 5 / 392 | 4 / 360 | 4 / 360 | 3 / 224 |
| Two wide, 28 short | 5 / 632 | 5 / 664 | 5 / 632 | 4 / 480 |

The [first mask trial](first.patch) reserved eight slots when a
41–80 byte field had a continuation among the first four bytes of a
mixed window. A valid field that long has at least five values. This
alone cannot predict the second allocation.

- Four wide IDs leave eight bytes for scalar decoding. The [current
  decoder](profiles/readrear48/base-1000.svg) grows
  through 4 → 8 → 16 slots. [Starting at eight](profiles/readrear48/first-1000.svg)
  saves four slots and a request.
- Two wide IDs leave room for a batch of 16 singles. The [current
  decoder](profiles/readtwo48/base-1000.svg) goes straight from 4 to 18
  and then 36. [Starting at eight](profiles/readtwo48/first-1000.svg)
  still needs 18 and 36. The same number of calls now costs 32 more bytes.

### A push can hide an expensive read

The [second trial](trial.patch) checked a ten-byte first value and
sampled every fifth continuation bit before reserving. It avoided the
extra request bytes in the table. It also saved one allocation in
88 of the [168 earlier probes](allocations.json) and increased none.

Then try three `-1` IDs and eight `128` IDs. The 46-byte payload ends
with exactly one 16-byte batch of pairs. The last sample at byte 30
(zero-based) sees a continuation. Byte 35 would have shown a terminator.
The check misses the batch.

| Decoded vector only | Current | Second trial |
| --- | ---: | ---: |
| Slot requests on first read | 4 → 11 | 8 → 16 |
| Bytes requested through first read | 120 | 192 |
| Bytes requested through two pushes | 296 | 192 |

The [storage test](../../../tests/repeated_storage.rs) limits bytes on
the first read separately from total calls and bytes through both pushes.
It also edits without a preceding read, serializes and checks every
value after reparsing. The test excludes parsing from the counter.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_wide_prefix_bounds_read_and_edit_storage
```

The test landed at [`cdd87b7`](https://github.com/mingley/pure-protobuf/commit/cdd87b79969847ade9a74c91694fd12cb3ffc6bd).
To see it fail, apply [first.patch](first.patch) or [trial.patch](trial.patch)
separately with `git apply` in a disposable checkout at that revision,
then repeat the command. The first patch requests 496 bytes through the
edits where the limit is 464. The other fails the 120-byte first-read
check. Counting only the calls through both pushes misses both regressions.

The unchanged decoder passed 372 focused tests on Rust 1.100.0 and 311
on Rust 1.85.0. The [Google v35.1 run](conformance.json) on the clean
test commit covered Edition 2023. Both required passes and the recommended
pass each had 5,631 binary/JSON and 909 text successes.

## Full reads against Prost

Source [`6eec0c7`](https://github.com/mingley/pure-protobuf/commit/6eec0c70a488899d83a11e2f005fe1de92a855b3).
The [earlier comparison](../packed-getter-20261213/README.md) supplies
41 reads, seven read-and-push cases and three controls. We added three
reads and five edits at 48 payload bytes. Both peers parse fresh owned
messages from identical input, sum all IDs with wrapping arithmetic and
drop the message. Shared-input cases start with one clone of a pre-shared
`Bytes` per peer. Before timing, the consumer checks values, bytes after
editing and rejection of malformed input.

The table compares the second trial to the baseline. The first trial
failed the byte check and stopped before paired timing. The CPU columns
are median paired ratios on cores 4 and 2. A ratio above one favors the
denominator. Each block uses the faster linked Prost control per clock.

| Shape | Prost / current | Current / trial | Prost / trial | Current → trial instructions |
| --- | ---: | ---: | ---: | ---: |
| Eight short first | 0.87 / 0.86 | 0.98 / 0.97 | 0.85 / 0.84 | 1,988 → 1,998 |
| Four wide first | 0.78 / 0.79 | 1.13 / 1.11 | 0.89 / 0.87 | [2,298 → 2,108](profiles/readrear48/trial-1000.svg) |
| Two wide first | 1.16 / 1.16 | 0.99 / 0.98 | 1.16 / 1.16 | [2,328 → 2,344](profiles/readtwo48/trial-1000.svg) |
| Four wide first, then push | 0.72 / 0.72 | 1.10 / 1.11 | 0.79 / 0.81 | 2,374 → 2,184 |
| 256 one-byte IDs | 4.10 / 4.05 | 1.00 / 1.00 | 4.00 / 4.16 | 3,461 → 3,462 |
| 256 ten-byte IDs | 1.30 / 1.30 | 0.97 / 0.97 | 1.25 / 1.25 | 25,930 → 26,696 |

The last row never reserves eight slots. Checking capacity inside the
ten-byte path still adds work. The trial slowed **12 of 44 reads and
two of 12 reads followed by a push** by more than 1% on at least one
clock in both runs. In unchanged Prost code, two read cases moved over
2% in one capture and ten in the other. Treat small differences cautiously.

Both pbrs builds reached 3× Prost on CPU and elapsed time in **2/44**
reads across both captures, with 256 one-byte and 256 two-byte IDs.
Both lost on 27 reads. No edit reached 3× and nine of 12 lost. The
parse-only and cached controls are separate. These are generated
binding results. Kernel, reflection and RPCs have separate baselines.

### Individual latency

Warm p50 / p99 in ns for the four 48-byte operations on each CPU.
The timer alone cost 20 / 31 ns. The [first capture](paired-tails.json.gz)
and [repeat](long-tails.json.gz) include 16,384 samples per case and
build. The report prints both Prost links. These columns use the one
linked to current pbrs.

| Case | CPU | Current | Trial | Prost |
| --- | ---: | ---: | ---: | ---: |
| Eight short first | 4 | 130 / 160 | 130 / 190 | 120 / 150 |
| | 2 | 130 / 170 | 130 / 160 | 120 / 131 |
| Four wide first | 4 | 140 / 180 | 130 / 170 | 120 / 180 |
| | 2 | 140 / 171 | 130 / 210 | 111 / 200 |
| Two wide first | 4 | 140 / 190 | 141 / 220 | 171 / 191 |
| | 2 | 140 / 240 | 141 / 231 | 171 / 201 |
| Four wide first, then push | 4 | 151 / 220 | 141 / 241 | 121 / 150 |
| | 2 | 160 / 250 | 150 / 191 | 121 / 211 |

## Rebuild the comparison

Use Linux x86-64, Rust 1.100.0, Python 3.12, GNU patch, Valgrind 3.24.0
and protoc 35.1. Keep the source revision above and the commits used
by the [prior build](../packed-getter-20261213/build.sh) available. Choose
a second available CPU below the highest one. We used CPU 2 on a shared
AMD EPYC 9V74. The [build script](build.sh) verifies the [consumer
digest](sources.sha256) before compiling with thin LTO and one codegen unit.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-mask-20261213"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
cd "$(mktemp -d)"
for build in base first trial; do
    bash "$study/build.sh" "$build"
done
python3 -B "$study/prefix.py" --capture
bash "$study/profile.sh"
python3 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3 -B "$study/check.py" --capture 2
python3 -B "$study/prefix.py" --results "$PWD"
```

The [profile script](profile.sh) subtracts fixed costs using 500 and
1,000 operations. Allocation counters run in separate executables.
[Batch data](paired.csv.gz) and the [four-times longer repeat](long.csv.gz)
each include 16 paired timing blocks. Both [first](paired.json) and
[second](long.json) runs recorded zero cgroup throttles. The
[owner check](owners.json) still releases large shared inputs with a
tiny packed field at 1,025 and 65,536 bytes and shares at 1,024.

**Next experiment.** Before another hint, try processing the first
allocation outside the recurring ten-byte path. Bound both possible
batch sizes for the next growth. Require the 46-byte and 48-byte
controls above to pass first. Then compare the [medium lists](../packed-reserve-20261211/README.md),
reused capacity, split reads, appends and malformed-input prefixes.
For 256 negative IDs the second trial added 766 instructions without
saving a single allocation. Use that control to check the cost of the
loop before running a full comparison.
