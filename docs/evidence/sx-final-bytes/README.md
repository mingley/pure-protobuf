# Skipping a 96 KiB copy in SX Large

**December 15, 2026 · local dev-loop · [Before](https://github.com/mingley/pure-protobuf/commit/d1417d4496d78481a71e4299627774afef9ef0bb) · [After](https://github.com/mingley/pure-protobuf/commit/d2cd5c4713251ae0cab4e10566da7347b0a962ba) · [Reproduce](#reproduce)**

A 16 KiB blob ends the 114,754-byte SX message. When parsing an
ordinary byte slice, pbrs now saves **98,370 copied bytes** per
message. Heap bytes live after parsing fell **17.8%**, from
**551,704 to 453,328**. Parse and drop used **3.09% fewer
instructions**. Prost retained 210,265 bytes in the [earlier
comparison](../sx-record-decode/README.md#original-114754-byte-fixture).

## Why the last field matters

The decoder can borrow a window of an existing buffer. If no
private buffer exists when it reaches the last field, copying
earlier bytes cannot help a subsequent field. The
[previous shortcut](../../benchmarks/codec-throughput-20261118.md#borrowed-input-with-a-final-bytes-field)
covered payloads up to 4 KiB. [The runtime](../../../src/lazy.rs)
now also skips a prefix of at least 4 KiB on supported frames.
The large-field path retains the offset check above `u32::MAX`.

Shared `Bytes` input still uses the same ownership rules. Existing
private buffers and fields followed by other data use the same
windows as before. A large payload with a small prefix retains its
old path. This change needs no schema change or regeneration.

### What was copied?

The [generated consumer](copy.rs) enables `copy-counts` and checks
each result against the canonical Prost output. These are payload
bytes copied into private `Wire` buffers. Heap totals below include
allocation metadata stored inside the requested blocks and alignment.
[Base](base/copy.txt) · [Trial](trial/copy.txt)

| Input | Before | After |
| --- | ---: | ---: |
| Original, slice | 211,064 | 112,694 |
| Original, shared | 11,225 | 11,225 |
| Slice, no blob | 96,310 | 96,310 |
| Slice, blob first | 114,754 | 114,754 |
| Slice, blob first and last | 131,142 | 131,142 |
| Slice, final 4,096 bytes | 100,406 | 100,406 |
| Slice, final 4,097 bytes | 198,776 | 100,407 |

In the original, both versions make 1,001 private copies. The first
1,000 account for 96,310 bytes in either version. The last copy
fell from 114,754 bytes to 16,384. A separate control keeps a
4,097-byte blob fixed and varies the prefix. At 4,095 bytes both
versions copy 8,192 bytes. At 4,096 the new one copies just 4,097.

### Instructions and allocations

[Callgrind before](sx-slice-drop-base.svg) · [After](sx-slice-drop-trial.svg) ·
[Allocation and instruction counts](costs.jsonl) · [Live bytes](live.jsonl)

The direct call to `Wire::from_slice` under `Large::merge_inner`
fell from 115,140 to 16,619 instructions per parse. The subtree
for decoding the 1,000 records held at 2,145,087. Each row compares
the original and new runtimes on a fresh slice.

| Parse and drop | Allocation requests | Live bytes | Instructions |
| --- | ---: | ---: | ---: |
| 64 records | 260 | 60,696 → 54,688 | 210,210 → 204,136 |
| 256 records | 1,028 | 160,752 → 136,064 | 814,704 → 789,945 |
| 1,000 records | 4,004 | 551,704 → 453,328 | 3,188,944 → 3,090,321 |
| 1,000 with a 4,096-byte blob | 4,004 | 432,400 → 432,400 | 3,072,871 → 3,072,874 |
| 1,000 with a 4,097-byte blob | 4,004 | 530,776 → 432,408 | 3,175,205 → 3,072,876 |
| 64 KiB blob without records | 2 | 65,712 → 65,712 | 67,373 → 67,378 |

Across 56 operations the request count stayed fixed. Requested bytes
fell in 15 and stayed level elsewhere. No retained-byte count grew
in 34 ownership checks. The largest instruction increase was 0.028%.
The baseline rerun matched all [prior](../sx-record-decode/README.md)
allocation and retention numbers. Instruction counts differed by
at most 0.27% across runs of the same baseline binary.

## Does the copy saving help latency?

For slice parse and drop the new runtime used less CPU in all ten
pairs and had lower p99 in nine. For a full read it used less CPU
in all ten pairs and had lower p99 in seven. Keeping a first record
showed little change in p99.

These [paired measurements](times.jsonl) compare the two **pbrs**
binaries with the same executable name and CPU affinity. Each cell
is **before → after** in microseconds. Each process times 1,001
individual operations for the original fixture. We report the median
of process means for CPU and the median of process percentiles for
wall time. See [the timing boundaries](../sx-record-decode/README.md#measurement-boundaries)
for the shorter controls.

| SX Large operation | CPU | p50 | p99 |
| --- | ---: | ---: | ---: |
| Slice parse and drop | 276 → 250 | 260 → 239 | 507 → 394 |
| Slice full read | 319 → 303 | 302 → 290 | 618 → 480 |
| Slice keep first | 225 → 225 | 219 → 217 | 360 → 361 |
| Shared parse and drop | 253 → 259 | 243 → 245 | 403 → 393 |
| Shared full read | 310 → 304 | 298 → 291 | 508 → 450 |
| Shared keep first | 236 → 225 | 220 → 215 | 446 → 364 |

Shared-input timings moved even though the parser takes the same
path. Keep this variation in mind when interpreting small changes
on a shared host.

### Rechecking the short controls

The first pass flagged two eight-record slice operations with higher
p50 in nine of ten pairs. The 64 KiB slice with no records had higher
p99 in eight. The [longer recheck](recheck.jsonl) used 10,001 calls
per process and all 24 permutations of two runs of each binary. It
also covered the matching shared inputs. Entries are median paired
changes for the two trial runs relative to the first baseline run.
Negative means faster.

| Slice control | CPU | p50 | p99 |
| --- | ---: | ---: | ---: |
| Eight records, drop | +1.11% / −2.01% | +0.03% / +0.53% | +4.09% / +4.78% |
| Eight records, read | +0.28% / +0.08% | +0.71% / +0.71% | −2.52% / −4.47% |
| 64 KiB, drop | +0.44% / +0.85% | 0% / 0% | −0.30% / −0.43% |

The eight-record full read kept a small p50 loss. Both trial runs
had a higher p99 for eight-record drop, with 10 wins in 24 comparisons
each. A second run of the baseline itself won 9/24, and the first
pass favored the trial in 7/10. The 64 KiB p99 loss did not recur.
None of these controls skips a prefix. Recheck the small-message
cost on a dedicated host before extrapolating to service tails.

## Standard SX results

The [Rust drivers](../../../bench/sx/README.md#compare-the-rust-codecs)
produced 60 paired results, three repeats per case in each order.
pbrs led all 60 against Prost 0.14.6. Each time is a median in
nanoseconds. Ratios divide Prost time by pbrs time. The SX driver
times long batches. Encode reuses a parsed message and output buffer.

| Message | Operation | [pbrs first](pbrs-first.jsonl) pbrs / Prost ns | Ratio | [Prost first](prost-first.jsonl) pbrs / Prost ns | Ratio | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Small | decode | 42.32 / 77.90 | 1.84× | 43.37 / 77.73 | 1.79× | 6/6 |
| Small | encode | 14.58 / 24.23 | 1.66× | 13.99 / 25.05 | 1.79× | 6/6 |
| Nested | decode | 631.29 / 726.70 | 1.15× | 653.93 / 734.37 | 1.12× | 6/6 |
| Nested | encode | 149.39 / 347.53 | 2.33× | 150.84 / 355.86 | 2.36× | 6/6 |
| Numbers | decode | 342.33 / 3,131.18 | 9.15× | 339.88 / 3,327.42 | 9.79× | 6/6 |
| Numbers | encode | 58.37 / 4,043.50 | 69.27× | 59.54 / 4,149.26 | 69.69× | 6/6 |
| Strings | decode | 3,104.65 / 4,745.96 | 1.53× | 3,052.37 / 4,848.19 | 1.59× | 6/6 |
| Strings | encode | 532.28 / 759.86 | 1.43× | 538.18 / 733.51 | 1.36× | 6/6 |
| Large | decode | 227,016.52 / 266,205.65 | 1.17× | 229,316.00 / 273,887.89 | 1.19× | 6/6 |
| Large | encode | 25,932.88 / 82,179.78 | 3.17× | 26,486.21 / 79,525.89 | 3.00× | 6/6 |

Both `Numbers` operations and `Large` encode cleared 3× by median
in each order. The reverse-order `Large` encode ratio was **3.003×**.
Only three of six individual pairs reached 3× on that operation.
The write path is unchanged. This parser change does not establish
a general encoding speedup. Packed values can stay in wire form
until the [first read](../sx-record-counts/README.md).

`Large` decode at **1.17–1.19×** still falls well short of the target.
The [previous SX comparison](../sx-strings-runs/README.md#standard-sx-results)
was 1.16–1.18×. Use the paired runtime tests above to judge the change.
The [other SX peers and RPC cases](../../gap-audit.md#sx-benchmark-coverage)
still need same-host confirmation.

## Reading every field

Prost still won every full-read p50 comparison on both inputs.
pbrs won every p50 comparison for parse and drop and for keeping
the first record. This [separate run](prost/times.jsonl) compares
the two libraries in one executable using the [same individual-call
probe](../sx-record-decode/README.md#measurement-boundaries) as before.
Both return owned messages with their default generated field types.
Each full read consumes the packed values and checksums every field.

Each cell shows **pbrs / Prost** in microseconds. Wins count the
pairs in which pbrs had lower p50. CPU uses the median of process
means. Wall times use the median of process percentiles.

| Input and work | CPU | p50 | p99 | p50 wins |
| --- | ---: | ---: | ---: | ---: |
| Slice, parse and drop | 256 / 276 | 240 / 255 | 438 / 444 | 10/10 |
| Slice, full read | 305 / 276 | 290 / 266 | 528 / 426 | 0/10 |
| Slice, keep first | 228 / 277 | 215 / 253 | 398 / 564 | 10/10 |
| Shared, parse and drop | 252 / 269 | 241 / 257 | 404 / 467 | 10/10 |
| Shared, full read | 313 / 283 | 296 / 272 | 505 / 453 | 0/10 |
| Shared, keep first | 228 / 260 | 218 / 251 | 395 / 379 | 10/10 |

The [allocation counts](prost/costs.jsonl) help explain why this
workload deserves its own comparison. Slice parse requested 4,004
allocations for pbrs and 3,812 for Prost. Full reads took 5,029 and
3,812 respectively. [Heap bytes live](prost/live.jsonl) after a
slice full read were 482,128 and 210,265. Keeping just the first
record retained 320 and 43. A shared message can keep its caller's
buffer alive, so it retained 494,826 and 210,265 bytes after a read.

## Correctness and remaining work

The [new tests](../../../src/lazy.rs) first reproduced the unnecessary
parent copy. They cover both boundaries, shared and private backing,
nonfinal data and clones after dropping input. [Google v35.1](conformance.json)
passed 5,631 binary/JSON and 909 text tests in each of two required
runs and the recommended run through Edition 2023. Stable passed
407 focused tests including the live offline consumer. Rust 1.85.0
passed 394. The embedded allocation-only check, Clippy, regeneration
of all 13 bundled bindings and both SX adapter tests passed.

The 14 repository controls kept allocation, byte and copy totals.
The largest instruction increase was 0.012%. Revert the optimization
if those controls grow above 1% in instructions, memory use grows,
a tail loss repeats or the target saving falls below 2% on both
instructions and requested bytes.

The 1,000 record merges still account for most of the decode work.
Reading the packed fields still adds 1,025 allocation requests.
PK-33j should isolate the short input buffers from the first decoded
vectors and check a detached record. The [earlier inline storage
work](../packed-prefix-20261214/README.md#next-experiment) and
[edited-output experiments](../sx-record-cache/README.md) identify
clone and repeat-write controls worth keeping.

## Reproduce

Use the [same Linux setup](../sx-record-decode/README.md#collect-a-fresh-comparison)
as PK-33h, with `SX_GRPC_DIR` set to the [pinned inputs](../../../bench/sx/README.md#compare-the-rust-codecs).
We used Rust 1.100.0, Valgrind 3.24.0, protoc 35.1, Linux 6.18.64
and CPU 0 on a shared AMD EPYC 9V74 host. Direct access to the SX
repository was unavailable. The [reconstructed fixtures](../sx-codec/README.md#reproduce-and-interpret)
matched the checked-in hashes. Check against the upstream files before
any external submission.

To replay from the repository root, use Python 3.10+.

```sh
d=docs/evidence/sx-final-bytes
python3 -B "$d/compare.py"
python3 -B "$d/check_tails.py"
python3 -B docs/evidence/sx-record-decode/measure.py replay "$d/prost"
for order in pbrs prost; do
    python3 -B bench/sx/report.py "$d/$order-first.jsonl"
done
paste "$d"/{base,trial}/copy.txt
```

### Collect fresh evidence

Start with a clean checkout. Keep both worktrees for the repository
checks below. The two scripts compile the same generated consumer in
each tree. [Hashes](hashes.txt) identify the builds in this comparison.

```sh
set -euo pipefail
d="$PWD/docs/evidence/sx-final-bytes"
probe="$PWD/docs/evidence/sx-record-decode"
work=$(mktemp -d)
base=d1417d4496d78481a71e4299627774afef9ef0bb
trial=d2cd5c4713251ae0cab4e10566da7347b0a962ba
export CARGO_TARGET_DIR="$work/target"
bash "$probe/prepare.sh" "$work/tools"
for role in base trial; do
    git worktree add --detach "$work/src-$role" "${!role}"
    (
        cd "$work/src-$role"
        bash "$work/tools/build.sh" "$work/$role"
        bash "$d/copy.sh" > "$work/$role/copy.txt"
    )
    cmp "$work/$role/copy.txt" "$d/$role/copy.txt"
done
python3 -B "$d/compare.py" profile "$work"
for role in base trial; do
    python3 -B "$work/tools/flame.py" "$work/sx-slice-drop-$role.cg"
done
taskset -c 0 python3 -B "$d/compare.py" pair "$work"
python3 -B "$d/compare.py" replay "$work"
```

To rerun the [short controls](recheck.jsonl), use the same binaries.
To measure against Prost, run the earlier paired driver with this
trial binary. The scripts create new result files.

```sh
taskset -c 0 python3 -B "$d/check_tails.py" run "$work"
python3 -B "$d/check_tails.py" "$work"
python3 -B "$probe/measure.py" profile "$work/trial"
taskset -c 0 python3 -B "$probe/measure.py" pair "$work/trial"
python3 -B "$probe/measure.py" replay "$work/trial"
```

To repeat the standard score, use the [original driver commands](../../../bench/sx/README.md#compare-the-rust-codecs)
at `d2cd5c4` with three repeats. Repeat with `DRIVERS="codec-prost codec-pbrs"`
and a fresh output file. Use a different scratch directory from the
comparison above.

### Repository checks

The [base](base/guard.json) and [trial](trial/guard.json) reports
cover the existing codec, mixed-message and 64 KiB controls. Both
used 100 iterations and three repeats. Only compare the counters
in these two reports. Other builds ran alongside the repository
checks. The dedicated timings ran after compilation finished.

```sh
cells=codec.pbrs.owned_decode,codec.pbrs.parse_touch
cells+=,codec.pbrs.tags_32_owned_decode,codec.pbrs.tags_32_parse_touch
cells+=,codec.pbrs.small_name80_encode,codec.pbrs.small_name80_decode
cells+=,codec.pbrs.map_8_parse_touch,codec.pbrs.map_64_parse_touch
cells+=,codec.pbrs.blob_parse_64kib,codec.pbrs.blob_parse_shared_64kib
cells+=,codec.pbrs.blob_parse_mixed,codec.pbrs.blob_parse_shared_mixed
cells+=,codec.pbrs.blob_touch_64kib,codec.pbrs.blob_touch_mixed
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
    checks=(--locked -p pbrs --lib --test string_arm --test repeated_storage
        --test runtime --test typed --test fuzz_parse --test depth)
    cargo test "${checks[@]}" --test codegen_compat
    cargo +1.85.0 test "${checks[@]}"
    cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
    cargo clippy --locked --all-features -p pbrs --lib --test string_arm --test repeated_storage -- -D warnings
    ./scripts/conformance.sh
)
```
