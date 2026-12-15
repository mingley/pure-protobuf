# Reading 1,000 packed fields without growing their vectors

**December 15, 2026 · PK-33k and PK-33l · local dev-loop · [Replay](#replay)**

[`65de24d`](https://github.com/mingley/pure-protobuf/commit/65de24d019c6eb9a36901760a03469f005585b04)
removed **25 allocation requests** from the first full read of SX
`Large`. Against [`df6f452`](https://github.com/mingley/pure-protobuf/commit/df6f4520fc98c1a852f4c050d76dce6a2079c305),
first-read p50 fell about **10.5%** on both inputs in 12 paired checks.
Existing generated bindings get this change with the runtime.

Parsing and reading every field still favored Prost on median latency.
The [standard SX driver](#standard-sx-results) leaves these vectors
unread. That score cannot measure this improvement.

## Standard SX results

The [locked Rust drivers](../../../bench/sx/README.md#compare-the-rust-codecs)
used the [same input hashes](../../../bench/sx/fixtures.sha256).
Access to the SX Git remote returned HTTP 403. We used the
[reconstructed fixtures and driver](../sx-codec/README.md#reproduce-and-interpret).
Verify results on a direct checkout before submitting upstream.

Each cell shows pbrs / Prost 0.14.6 time in ns, then the ratio of
Prost time to pbrs time. Each run takes the median of 15 batches.
The table gives medians over three runs in each order. A ratio
above one favors pbrs. Encode reuses a parsed message and output
buffer. These batch medians do not measure individual-call tails.

| Message | Operation | [pbrs first](standard/pbrs-first.jsonl) pbrs / Prost ns | Ratio | [Prost first](standard/prost-first.jsonl) pbrs / Prost ns | Ratio | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Small | decode | 43.19 / 80.33 | 1.86× | 42.83 / 79.87 | 1.86× | 6/6 |
| Small | encode | 14.45 / 24.94 | 1.73× | 14.28 / 24.34 | 1.70× | 6/6 |
| Nested | decode | 676.84 / 736.14 | 1.09× | 635.92 / 727.19 | 1.14× | 6/6 |
| Nested | encode | 162.95 / 362.03 | 2.22× | 150.59 / 354.70 | 2.36× | 6/6 |
| Numbers | decode | 356.45 / 3,198.97 | 8.97× | 341.86 / 3,048.55 | 8.92× | 6/6 |
| Numbers | encode | 61.00 / 4,062.67 | 66.60× | 60.17 / 4,026.76 | 66.92× | 6/6 |
| Strings | decode | 3,333.75 / 4,939.20 | 1.48× | 3,335.29 / 4,822.12 | 1.45× | 6/6 |
| Strings | encode | 578.05 / 723.90 | 1.25× | 545.62 / 742.29 | 1.36× | 6/6 |
| Large | decode | 237,975.88 / 277,093.23 | 1.16× | 234,364.48 / 271,791.12 | 1.16× | 6/6 |
| Large | encode | 27,767.32 / 81,299.31 | 2.93× | 26,921.49 / 80,869.82 | 3.00× | 6/6 |

pbrs led all 60 pairs. **15 of 60 reached 3×.** Only `Numbers`
decode and encode cleared that target by median in both orders.
`Large` encode reached it in three of six pairs, with ratios of
2.928× and 3.004× from the two sets of medians. `Nested` decode
came closest to a tie at 1.09× and 1.14×. There was no recorded
cgroup throttling during these runs.

Use the [SX instructions](../../../bench/sx/README.md#compare-the-rust-codecs)
at `65de24d`, including both driver tests and the fixture checks. For
the second run, set `DRIVERS="codec-prost codec-pbrs"` in the
`REPEAT=3` command and write to a new file. See the
[driver hashes](standard/hashes.txt) and the [previous run](../sx-final-bytes/README.md#standard-sx-results).
These are local comparisons with one Rust peer. The full set of SX
drivers and all RPC cases remain separate work.

## Where the requests went

Each of the 1,000 generated records has a packed `uint32` field.
[Before](base/hist.txt), 200 fields held four values and 800 held
five to eight. Two of the five-value fields used seven wire bytes
and 23 used eight. Those 25 vectors grew from four slots to eight.
**182 four-value fields used those same lengths.** Reserving eight
for all of them would retain extra memory.

The [decoder](../../../src/packed.rs) keeps supplied storage. For an
empty vector with no capacity and a terminated 5–8 byte run, it
overlaps the first and last four bytes and counts each continuation
bit once. Byte length minus continuations gives the number of
values. That selects the four or eight slots ordinary pushes would
reach. On eligible 9–15 byte runs it keeps the existing proof that
there are at least five values. Both paths allocate directly.
The varint reader still handles each value and error.

[Afterwards](trial/hist.txt), each vector takes one allocation.
Requested bytes for this step fell from 29,200 to 28,800. Live
bytes stayed at 28,800. The 32 retention checks matched the base.
A complete read still retained 482,128 bytes from a slice and
494,826 from shared input, versus 210,265 for Prost on either input.
Keeping just the first record retained 320 and 264 bytes against
Prost's 43. `Record`, `Large` and `PackedU32` stayed at 48, 80 and
8 bytes on this machine.

| Slice operation | Requests before → after | Prost | pbrs instructions before → after |
| --- | ---: | ---: | ---: |
| Parse and drop | 4,004 → 4,004 | 3,812 | 3,096,510 → 3,096,510 |
| Read after parsing | 1,025 → 1,000 | 0 | 903,199 → 829,889 |
| Read again | 0 → 0 | 0 | 319,524 → 319,524 |
| Parse, read and drop | 5,029 → 5,004 | 3,812 | 4,137,613 → 4,064,302 |
| Parse, clone, drop original, read clone | 8,032 → 8,007 | 6,815 | 5,610,588 → 5,536,668 |
| Parse and forward | 4,018 → 4,018 | 3,826 | 4,118,200 → 4,118,200 |
| Parse, read, edit and write | 6,443 → 6,418 | 4,226 | 5,788,147 → 5,717,961 |

Prost decodes its vectors while parsing. Compare complete operations
when choosing a library. The first and cached reads exclude setup
and destruction. Forward and edit include a fresh output buffer.

### What the profiles show

Inspect first reads on [slices before](slice-first-base.svg) and
[after](slice-first-trial.svg), or [shared input before](shared-first-base.svg)
and [after](shared-first-trial.svg). Callgrind counts simulated
instructions. The profiler cannot isolate allocator time. These
[separate controls](parts.jsonl) run 1,000 operations per sample.
The decoder uses real counts re-encoded from Prost values. Its
preallocated control prepares each destination before timing.
The cache control initializes or reads empty vectors without decoding.
These components have different memory layouts and cannot be added
together to estimate the cost of the generated getter.

| Control over 1,000 records | Instructions before → after | p50 before → after, µs |
| --- | ---: | ---: |
| Initialize empty caches | 86,038 → 86,038 | 5.89 → 5.87 |
| Read initialized caches | 7,038 → 7,038 | 0.31 → 0.31 |
| Decode into fresh vectors | 479,774 → 411,548 | 25.16 → 21.20 |
| Decode into prepared vectors | 197,156 → 197,606 | 10.89 → 10.98 |

## Timing the generated API

These are medians of six process runs on the original 114,754-byte
message. Each process timed 1,001 individual operations. CPU is the
mean per operation within each run. All times are in µs.

| Operation | Base CPU / p50 / p99 | Trial CPU / p50 / p99 | Prost 0.14.6 CPU / p50 / p99 |
| --- | ---: | ---: | ---: |
| Slice parse and drop | 258 / 242 / 512 | 258 / 241 / 429 | 273 / 259 / 433 |
| Slice first read | 60 / 57 / 112 | 54 / 50 / 111 | 14 / 13 / 42 |
| Slice parse, read and drop | 313 / 294 / 515 | 306 / 287 / 495 | 288 / 275 / 444 |
| Shared parse and drop | 258 / 245 / 429 | 256 / 242 / 446 | 278 / 267 / 431 |
| Shared first read | 58 / 54 / 121 | 51 / 46 / 110 | 14 / 12 / 46 |
| Shared parse, read and drop | 309 / 292 / 525 | 297 / 283 / 461 | 292 / 281 / 447 |

pbrs beat Prost in all six parse-and-drop p50 pairs per input.
Including the read, it won one slice and three shared pairs. Compare
[all six orders](times.jsonl) and the [Prost counters](prost.jsonl).
There is no 3× result here.

### How the variants compared

1. [Reserving on an empty vector](reserve.patch.gz) eliminated all
   25 extra requests but failed [seven instruction controls](reserve.jsonl).
   Reading 64 mixed-width four-value arrays cost 9.14% more on a slice.
2. [Allocating directly and using `count_ones`](count-ones/direct.patch.gz)
   passed the instruction check. The same four-value read still took
   1.48% longer at p50 in the [first pass](count-ones/times.jsonl) and
   1.24% longer in [12 repeats](count-ones/repeat.jsonl). It lost
   11 of those 12 comparisons.
3. [Summing the flags with one multiply](flags.patch.gz) lowered
   four-value first-read instructions by 7.34%. Its [boundary check](boundary/repeat.jsonl)
   won all 12 p50 pairs on that input. Each byte contributes at most
   one, so the highest byte holds the sum without carries. Across
   [94 operations](trial.jsonl), instructions fell in 68 and
   allocation requests in 36. No counter rose against the [base](base.jsonl).
   Performance on 32-bit targets remains unmeasured.

### Which results repeated?

Each [recheck](repeat.jsonl) used the trial and two invocations of
the base binary in all six orders twice. The second base gives a
measure of timing noise. Recheck selection includes first and full
reads on both inputs, the four-to-five value boundary and every cell
with a higher p99 in at least five pairs or higher CPU or p50 in all
six. The following changes are medians of ratios within each pair.
Negative means less time. Wins count strictly lower p50 values.

| Operation | Trial CPU | Trial p50 | p50 wins | Trial p99 | Base repeat p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Slice first read | −8.81% | −10.61% | 12/12 | −6.25% | −4.91% |
| Shared first read | −9.60% | −10.54% | 12/12 | −4.77% | +0.82% |
| Slice parse and read | +0.44% | −1.33% | 9/12 | +12.87% | +5.32% |
| Shared parse and read | −2.18% | −1.03% | 7/12 | −8.49% | −4.01% |
| Slice first read, mixed four | +0.62% | −3.21% | 12/12 | −5.74% | −2.19% |
| Slice first read, mixed five | −33.59% | −36.71% | 12/12 | −42.31% | +5.42% |
| Shared parse and keep first record | +4.15% | +2.32% | 0/12 | +8.42% | +2.21% |

The slice full-read p99 changed direction from −10.05% in the
initial comparison. Keeping just the first record also looked
slower, though the [clone path](../../../src/packed.rs) copies the
unread field without decoding it. Both builds took 24,948,468
instructions for eight of these operations. In the
[smaller consumer](../sx-record-decode/README.md), the same check
took 24,899,295 instructions in both builds.

The p50 loss on shared retention did not repeat. The
[smaller consumer](layout/repeat.jsonl) won seven of 12 pairs
(−0.53%). The [original binaries](layout/same/repeat.jsonl)
won eight (−0.62%). The full slice read's p99 rose 16.19% in
the smaller build, where a repeat of the unchanged base rose
21.08%. It fell 4.10% with the original binaries. There is no
consistent tail improvement.

The split-field slice deserves a separate check. Its first read
after parsing already has the merged values. Requests stayed at
zero and instructions at 319,524. Despite that, paired p99 rose
32.94% in the initial sample and 14.26% and 20.11% in the two
short rechecks. Comparing with the second base instead gave
+0.51% and +4.70%.

[Increasing to 5,001 calls per process](layout/long/repeat.jsonl)
put roughly 50 calls in each process's slowest 1%. Across 12
balanced groups CPU moved −2.26%, p50 −0.16% and p99 −1.52%.
The p99 was lower in eight. The short-run loss did not persist at
that sample size. Keep this control for future work on split runs.

### Scope and correctness

The [consumer](first.rs) extends the [previous harness](../sx-count-storage/README.md#how-the-tests-work).
It checks generated values and canonical wire bytes against Prost
for slice and shared inputs. Cases include counts alone, two runs,
an explicit empty field and 64 records of four through nine values
using one-byte and mixed widths. It checks clone and mutation after
owner drop, concurrent first and cached reads, nonminimal values,
narrowing to 32 bits, overflow and a truncated later run.
The [allocation test](../../../tests/repeated_storage.rs) failed on
the base with five one-byte values and two requests. The existing
[scalar comparison](../../../src/packed/wire_tests.rs) checks all
65,535 short continuation patterns for decoded prefix, error and
capacity. The storage test also covers caller-provided vectors.

The main sample used 401 calls for counts-only and split inputs,
1,001 for the rest. Rechecks used 1,001 on 1,000-record messages and
10,001 on smaller controls. Each operation used four samples on a
separate allocation build and eight for Callgrind. CPU 0 on a shared
host can vary between runs. Treat p99 as a regression screen.

At `65de24d` the [Google v35.1 suite](conformance.json) passed
5,631 binary/JSON and 909 text cases in each of two required runs
and one recommended run. Nothing was skipped. The pinned runner
stops at Edition 2023. Local checks passed 408 tests on stable,
including the offline cross-version gRPC consumer, and 395 on
Rust 1.85. The alloc-only ARM build, 13 regenerated binding checks,
Clippy, both SX driver tests and the SX driver’s `--check` mode passed.

## Next step

Measure the cost of the `Box<Leaf>` in the owned-message profile.
[Removing the field](../sx-record-decode/README.md) saved 1,000
requests. The generated pbrs record stores that child in a box and
Prost stores it inline. PK-33m should measure the tradeoff with
larger parent records, including absent and sparse children. The
current change leaves child storage, encoding, input sharing and
cache publication unchanged.

## Replay

Run these commands at the repository root with Python 3.12. The
[main comparison](reads.py) reports requested bytes, Callgrind
instructions and CPU, p50 and p99 in ns. Its last three columns
are paired changes against the base. The [recheck](recheck.py)
uses the original timing signals to choose which controls to repeat.

```sh
d=docs/evidence/sx-count-read
python3 -B "$d/reads.py"
python3 -B "$d/recheck.py"
python3 -B "$d/recheck.py" "$d/count-ones"
python3 -B "$d/recheck.py" --boundary "$d/boundary"
python3 -B "$d/screen.py"
python3 -B "$d/layout.py"
for order in pbrs prost; do
    python3 -B bench/sx/report.py "$d/standard/$order-first.jsonl"
done
root=$PWD
(cd "$d/prefix" && python3 -B "$root/docs/evidence/packed-prefix-20261214/prefix.py" --work)
```

### Collect fresh data

Start with [the SX checkout and fixture verification](../../../bench/sx/README.md#compare-the-rust-codecs)
through `sha256sum`. We used Rust 1.100.0, protoc 35.1, Valgrind
3.24.0, Linux 6.18.64 and an AMD EPYC 9V74. Both generated Rust
drivers use the same [consumer](first.rs) and release profile.
The [record checks](../sx-count-storage/counts.rs) run on both
timing and allocation binaries. The [hashes](hashes.txt) identify
the local executables. Paths and toolchains can change the hashes.

```sh
set -euo pipefail
root=$PWD
d="$root/docs/evidence/sx-count-read"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
git worktree add --detach "$work/src" df6f4520fc98c1a852f4c050d76dce6a2079c305
bash "$d/prepare.sh" "$work/tools"
for role in base trial; do
    if [[ $role == trial ]]; then
        gzip -dc "$d/flags.patch.gz" | git -C "$work/src" apply -
    fi
    (cd "$work/src" && bash "$work/tools/build.sh" "$work/$role")
    "$work/$role/count" "$SX_GRPC_DIR/codec/data" hist > "$work/$role/hist.txt"
    python3 -B "$d/reads.py" profile "$work" --role "$role"
    for src in slice shared; do
        python3 -B "$work/tools/flame.py" "$work/$src-first-$role.cg"
    done
done
python3 -B "$d/reads.py" profile "$work" --role prost
mkdir "$work/boundary"
ln -s "$work/base" "$work/trial" "$work/boundary/"
taskset -c 0 python3 -B "$d/recheck.py" --boundary run "$work/boundary"
taskset -c 0 python3 -B "$d/reads.py" pair "$work"
taskset -c 0 python3 -B "$d/recheck.py" run "$work"
python3 -B "$d/reads.py" replay "$work"
python3 -B "$d/recheck.py" "$work"
gzip -dc "$d/flags.patch.gz" | git -C "$work/src" apply -R -
git worktree remove "$work/src"
(cd "$(mktemp -d)" && bash "$d/prefix.sh" "$root")
```

For the rejected [reserve variant](reserve.patch.gz), repeat through
the trial profile in a fresh directory, substituting `reserve.patch.gz`.
To reproduce the second build, use `count-ones/direct.patch.gz` in
a new work directory and continue through `recheck.py`. To reproduce
the test failure alone, apply [the test](allocation-test.patch.gz)
to the base and run `cargo test -p pbrs --test repeated_storage
short_uint32_counts_allocate_once_at_the_fifth_value`.

The [packed-prefix suite](../packed-prefix-20261214/README.md) uses
ThinLTO and Prost 0.14.4. Compare pbrs within that separate build.
All 53 pbrs controls matched on instructions, calls and bytes. We
reused the [previous base capture](../sx-count-storage/prefix/base-work.json)
after checking the source, lockfile and harness for changes.

### Isolating the retention result

To [run the timing checks](layout.py) in two consumers, keep `work`
from the preceding script. The smaller consumer uses the original
Large harness. Its [base binary](layout/hashes.txt) was reused
from [PK-33i](../sx-final-bytes/hashes.txt). The source, manifest,
lockfile and probe matched. The second run uses the full consumer
without rebuilding it. Both run on CPU 0.

```sh
git worktree add --detach "$work/src-base" df6f4520fc98c1a852f4c050d76dce6a2079c305
git worktree add --detach "$work/src-trial" 65de24d019c6eb9a36901760a03469f005585b04
mkdir -p "$work/layout/same"
mkdir -p "$work/layout/long"
ln -s "$work/base" "$work/trial" "$work/layout/long/"
ln -s "$work/base" "$work/trial" "$work/layout/same/"
bash "$root/docs/evidence/sx-record-decode/prepare.sh" "$work/small"
for role in base trial; do
    if [[ $role == trial ]]; then
        gzip -dc "$d/flags.patch.gz" | git -C "$work/src-$role" apply --check -R -
    fi
    (cd "$work/src-$role" && bash "$work/small/build.sh" "$work/layout/$role")
done
taskset -c 0 python3 -B "$d/layout.py" run "$work/layout"
for path in layout/same layout; do
    for role in base trial; do
        valgrind --tool=callgrind --quiet --collect-atstart=no \
            --toggle-collect="*record_window" --callgrind-out-file="$work/layout/$role.cg" \
            "$work/$path/$role/time" "$SX_GRPC_DIR/codec/data" sx shared-keep 8 pbrs
        grep "^summary" "$work/layout/$role.cg"
    done
done
```

### Repository checks

The [base](base/guard.json) and [trial](trial/guard.json) dev-loop
reports cover 18 existing packed, unpacked, tag, string, map and
bytes operations. Allocation counts matched. The largest instruction
increase was 0.0624% for an 80-byte string decode. Compare only
these two counters. Compilation overlapped the repository checks.
The dedicated timing runs above had separate windows.

The following uses the same two worktrees and toolchains as the
preceding step. Start with a populated Cargo cache, including the
offline cross-version consumer, and install the ARM target for the
stable toolchain.

```sh
mkdir -p "$work/base" "$work/trial"
cells=codec.pbrs.owned_decode,codec.pbrs.parse_touch
cells+=,codec.pbrs.tags_32_owned_decode,codec.pbrs.tags_32_parse_touch
cells+=,codec.pbrs.small_name80_encode,codec.pbrs.small_name80_decode
cells+=,codec.pbrs.map_8_parse_touch,codec.pbrs.map_64_parse_touch
cells+=,codec.pbrs.blob_parse_64kib,codec.pbrs.blob_parse_shared_64kib
cells+=,codec.pbrs.blob_parse_mixed,codec.pbrs.blob_parse_shared_mixed
cells+=,codec.pbrs.blob_touch_64kib,codec.pbrs.blob_touch_mixed
cells+=,codec.pbrs.packed_256_owned_decode,codec.pbrs.packed_256_parse_touch
cells+=,codec.pbrs.unpacked_256_owned_decode,codec.pbrs.unpacked_256_parse_touch
for role in base trial; do
    baseline=()
    if [[ $role == trial ]]; then baseline=(--baseline "$work/base/guard.json"); fi
    (cd "$work/src-$role" && CARGO_TARGET_DIR="$work/devloop" ./scripts/devloop.sh \
        --iters 100 --repeats 3 --cells "$cells" "${baseline[@]}" --out "$work/$role/guard.json")
done
```

With Rust 1.85.0, the `thumbv7em-none-eabi` target and the offline
consumer's dependencies in the Cargo cache, run the compatibility
checks from the trial tree.

```sh
(
    cd "$work/src-trial"
    unset CARGO_TARGET_DIR
    cargo fmt --all -- --check
    ./scripts/regen-generated.sh --check
    checks=(--locked --offline -p pbrs --lib --test string_arm --test repeated_storage
        --test runtime --test typed --test fuzz_parse --test depth)
    cargo test "${checks[@]}" --test codegen_compat
    cargo +1.85.0 test "${checks[@]}"
    cargo check --locked --offline -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
    cargo clippy --locked --offline --all-features -p pbrs --lib --test string_arm --test repeated_storage -- -D warnings
    ./scripts/conformance.sh
)
```

Remove the two detached worktrees when finished.

```sh
git worktree remove "$work/src-base"
git worktree remove "$work/src-trial"
```
