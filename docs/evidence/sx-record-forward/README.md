# Forwarding SX Large without reading its counts

**PK-33a · local dev-loop · December 15, 2026 · [Before](https://github.com/mingley/pure-protobuf/commit/a0848a73a40da03ee61cb5d41d53e251ad7df1e0) · [After](https://github.com/mingley/pure-protobuf/commit/3719c402ea88cdcaaa04eddaf84b416d91c9a60c)**

A service that parses `Large` and writes a new buffer without touching
its fields now makes **4,019 allocation requests, down from 6,819**.
Prost 0.14.6 makes 3,826. Starting with an already parsed message,
the first write fell from 2,814 to **14 requests**, matching Prost.
All 14 requests remain on the second write.

With fresh output, parse plus forward used less CPU than the previous
build in **11 of 12** paired blocks for copied input and **10 of 12**
for shared input. The winner against Prost depends on ownership.
On CPU 2 and CPU 1 respectively, p50 for copied input was 401 and
426 µs versus Prost's 392 and 394 µs. With shared input pbrs took
423 and 429 µs versus Prost's 438 and 448 µs. The results fall short
of the 3× target. Tail latency varies substantially.

[Standard SX cases](#standard-sx-codec-cases) · [CPU and latency](#cpu-time-and-latency) · [Replay](#reproduce)

## Where the 2,800 requests went

Each of the 1,000 records contains four to eight `uint32` counts.
The earlier [read study](../sx-record-counts/README.md) showed that
decoding those arrays took 1,025 requests. The old writer decoded them
even if the application never read them. Building the encoded payloads
cost another 1,775 requests.

The [new writer](../../../src/packed.rs) checks the original bytes once.
A validated varint still needs two checks before forwarding. It must use
the fewest bytes possible and fit in 32 bits. For example, `80 01 00`
means 128 followed by zero and can pass through. `81 00` must become
`01`. The five-byte encoding of 2³² must become `00`.

The field retains canonical input until it changes. At the first mismatch
the writer copies the valid prefix and re-encodes the remaining values
after narrowing. An edit invalidates the cache. A custom codec keeps its
existing behavior because the new hidden setting defaults off.

Compare the [old](base.svg) and [new](trial.svg) first-write profiles.
The [first attempt](attempt.json) checked the wire window on repeated
writes. That increased instructions on `shared-again` by 3.24%, above
the [1% regression limit](../../plan/world-class/README.md).
Reading the published encoding first reduced those instructions by
0.83% from baseline. The final build reduced first-write instructions
by 46% and full forwarding instructions by 22–23%. Reading the fields
still costs more instructions than Prost.

## Cost per operation

Each cell shows **[before](base.json) / [after](trial.json) / [Prost](prost.json)**.
Requests include reallocations. Bytes are cumulative requests, including
the new size of a reallocation. The allocator runs separately from the
timer. Callgrind counted instructions inside eight samples per row.
Reversing the order reproduced every count.

| Work | Requests | Bytes | Instructions |
| --- | ---: | ---: | ---: |
| parse | 4,005 / 4,005 / 3,812 | 551,776 / 551,776 / 353,689 | 3,206,055 / 3,206,055 / 3,390,546 |
| first | 2,814 / 14 / 14 | 303,529 / 253,929 / 253,929 | 1,860,229 / 996,631 / 1,258,706 |
| again | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 495,891 / 466,379 / 1,257,797 |
| forward | 6,819 / 4,019 / 3,826 | 855,305 / 805,705 / 607,618 | 5,404,394 / 4,206,686 / 4,713,304 |
| read | 5,030 / 5,030 / 3,812 | 580,976 / 580,976 / 353,689 | 3,989,766 / 3,989,766 / 3,432,353 |
| edit | 7,415 / 7,415 / 4,226 | 878,569 / 878,569 / 626,818 | 5,682,353 / 5,677,519 / 4,976,164 |
| shared-first | 2,814 / 14 / 14 | 303,529 / 253,929 / 253,929 | 1,834,526 / 981,666 / 1,239,820 |
| shared-again | 14 / 14 / 14 | 253,929 / 253,929 / 253,929 | 462,673 / 458,827 / 1,239,197 |
| shared-forward | 6,817 / 4,017 / 3,825 | 654,777 / 605,177 / 591,234 | 5,280,535 / 4,088,856 / 4,730,544 |
| shared-read | 5,028 / 5,028 / 3,811 | 380,448 / 380,448 / 337,305 | 3,891,221 / 3,891,221 / 3,532,532 |
| shared-edit | 7,413 / 7,413 / 4,225 | 678,041 / 678,041 / 610,434 | 5,578,587 / 5,573,753 / 5,075,863 |
| long | 33 / 16 / 28 | 135,846 / 87,214 / 106,054 | 343,424 / 193,952 / 488,817 |
| numbers | 7 / 7 / 27 | 5,672 / 5,672 / 15,248 | 4,403 / 4,403 / 74,403 |
| small | 1 / 1 / 1 | 72 / 72 / 25 | 925 / 925 / 984 |

The [consumer](forward.rs) uses the same generated messages for all
six blocks. Its preflight compares both encoders with the original bytes,
then checks ordered values and edited output. Unless marked `shared-`,
both libraries receive a byte slice. Shared cases start with a
reference-counted `Bytes` owner and clone it for each parse. Converting a
private buffer to a shared owner is outside the measurement.

- `parse` parses and drops the whole message. `read` adds a sum of all counts.
- `first` writes a freshly parsed message. `again` adds a previous write
  outside the measurement. The parsed message is dropped outside both windows.
- `forward` includes parsing, writing and destruction. `edit` adds a read
  and appends 99 to each array before writing.
- Every measured write uses `Vec::new()` and drops the output inside
  the measurement. Neither library gets a separate size pass.
- `long` forwards one synthetic record with 2,560 counts, cycling through
  all five widths. `numbers` and `small` parse the other two SX fixtures.

## CPU time and latency

[Six blocks](times.jsonl) rotate all three implementations in both
orders on logical CPU 2. Each cell shows the median of the six mean
process CPU times or of the six elapsed time percentiles in nanoseconds,
again **before / after / Prost**. Each block measures 201 individual
operations per implementation. For `numbers` and `small` the percentiles
instead describe 401 batches of 16 and 256 messages respectively,
normalized by batch size.

### CPU 2

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 360,075 / 369,579 / 317,351 | 304,032 / 297,049 / 277,396 | 808,090 / 1,085,417 / 786,897 |
| first | 214,007 / 147,570 / 150,127 | 169,098 / 90,246 / 111,449 | 789,310 / 846,022 / 730,466 |
| again | 39,650 / 39,564 / 109,739 | 31,641 / 29,158 / 76,113 | 175,074 / 199,475 / 673,142 |
| forward | 540,972 / 457,900 / 440,931 | 482,538 / 401,304 / 392,462 | 1,237,778 / 1,068,846 / 964,320 |
| read | 352,142 / 369,130 / 320,744 | 293,194 / 296,406 / 274,698 | 1,126,936 / 1,087,333 / 676,336 |
| edit | 550,720 / 543,293 / 449,279 | 502,807 / 495,124 / 402,382 | 971,457 / 1,316,400 / 1,127,024 |
| shared-first | 180,622 / 114,427 / 125,691 | 146,795 / 96,243 / 108,626 | 424,986 / 280,022 / 353,620 |
| shared-again | 35,396 / 33,505 / 98,276 | 30,160 / 28,764 / 74,355 | 123,064 / 128,599 / 376,545 |
| shared-forward | 494,700 / 523,733 / 567,736 | 465,000 / 423,078 / 437,741 | 938,244 / 2,387,224 / 2,640,882 |
| shared-read | 379,517 / 349,363 / 318,595 | 300,204 / 299,514 / 275,156 | 1,573,268 / 743,796 / 612,245 |
| shared-edit | 554,361 / 561,870 / 499,718 | 518,444 / 465,802 / 410,706 | 1,304,907 / 2,221,560 / 1,205,557 |
| long | 21,418 / 9,299 / 36,680 | 17,206 / 7,772 / 26,595 | 96,229 / 29,904 / 152,842 |
| numbers | 389 / 385 / 5,070 | 317 / 311 / 4,266 | 602 / 564 / 14,770 |
| small | 100 / 78 / 80 | 71 / 71 / 72 | 330 / 282 / 288 |

### CPU 1 repeat

The [second grid](cpu1.jsonl) uses the same sample counts and binaries.

| Time | CPU ns | p50 ns | p99 ns |
| --- | ---: | ---: | ---: |
| parse | 351,380 / 370,841 / 328,707 | 300,471 / 307,200 / 289,568 | 848,542 / 1,175,172 / 738,383 |
| first | 190,734 / 128,091 / 133,583 | 167,163 / 90,940 / 107,514 | 442,020 / 634,323 / 519,309 |
| again | 42,963 / 49,982 / 109,477 | 32,135 / 30,282 / 78,472 | 209,892 / 303,650 / 300,101 |
| forward | 640,204 / 510,723 / 450,861 | 491,553 / 426,285 / 394,186 | 2,422,902 / 2,248,432 / 1,090,771 |
| read | 425,755 / 387,608 / 351,173 | 306,628 / 295,150 / 279,819 | 2,051,881 / 1,190,301 / 1,137,318 |
| edit | 625,402 / 620,710 / 522,665 | 508,874 / 524,894 / 423,088 | 2,090,224 / 1,634,820 / 1,435,763 |
| shared-first | 183,747 / 126,151 / 155,477 | 148,520 / 97,054 / 112,248 | 437,254 / 375,125 / 461,910 |
| shared-again | 45,439 / 41,979 / 99,076 | 30,781 / 30,055 / 76,513 | 192,023 / 205,392 / 335,154 |
| shared-forward | 588,949 / 506,057 / 544,065 | 487,778 / 428,534 / 447,541 | 2,133,737 / 1,839,698 / 1,379,307 |
| shared-read | 399,817 / 362,424 / 387,540 | 311,230 / 317,354 / 326,068 | 1,690,306 / 759,754 / 1,056,514 |
| shared-edit | 582,070 / 517,230 / 534,810 | 480,188 / 478,920 / 459,546 | 1,528,170 / 1,091,118 / 1,522,792 |
| long | 24,182 / 8,799 / 37,995 | 17,221 / 7,682 / 27,030 | 110,516 / 27,297 / 196,554 |
| numbers | 415 / 386 / 5,816 | 312 / 310 / 4,190 | 2,010 / 1,811 / 31,532 |
| small | 85 / 92 / 88 | 70 / 71 / 71 | 411 / 478 / 437 |

The first write used less CPU in all 12 paired blocks with each input
type. Median paired CPU reductions for the full forwarding operation
were 16.0% and 18.2% with copied input, and 3.3% and 12.7% with
shared input. Paired ratios can differ from the ratios of the table
medians.

There are important losses. Shared forwarding p99 rose from 0.94 to
2.39 ms on CPU 2 and fell from 2.13 to 1.84 ms on CPU 1.
First-write p99 on copied input rose on both CPUs. Parse-only CPU
time rose 4.3% and 1.5% on the two CPUs even though that operation
had identical instruction counts and allocations. The evidence
supports a reduction in work for forwarding. Repeat on a dedicated
host to resolve the latency and parse-only results.

## Standard SX codec cases

The [SX driver](../../../bench/sx/README.md#compare-the-rust-codecs)
measures decode separately and encodes the same message repeatedly
into a reused output buffer. It never times the complete first
forwarding operation above. The comparison uses the standalone
Prost 0.14.6 driver with SX’s workspace lock. The
diagnostic consumer above compiles both sets of generated bindings together.

pbrs had the lower median in **10 of 10 cases in each driver order**
and won **58 of 60** individual comparisons. `Small` and `Large`
decode each lost once and had a near tie in one order. Only
`Numbers` crossed 3× for both operations. Decoding can defer array
materialization, and repeated encoding can reuse a cached payload.
[Reading the values](../sx-record-counts/README.md) changes the work.

These are local results against one peer. The optimization above
targets first writes. It cannot explain changes in the parse-only
rankings from [earlier runs](../sx-codec/README.md). Other codecs
and both RPC endpoints have [separate coverage](../../gap-audit.md#sx-benchmark-coverage).

### pbrs first

[Three runs per case](sx-codec.jsonl) on CPU 0. A ratio above one
favors pbrs.

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 87.52 | prost | 87.60 | 1.001× | 2/3 |
| small | encode | 16.82 | prost | 30.55 | 1.82× | 3/3 |
| nested | decode | 772.65 | prost | 894.07 | 1.16× | 3/3 |
| nested | encode | 186.10 | prost | 428.65 | 2.30× | 3/3 |
| numbers | decode | 405.16 | prost | 3,605.60 | 8.90× | 3/3 |
| numbers | encode | 68.53 | prost | 4,567.06 | 66.64× | 3/3 |
| strings | decode | 4,908.08 | prost | 6,224.07 | 1.27× | 3/3 |
| strings | encode | 634.05 | prost | 895.38 | 1.41× | 3/3 |
| large | decode | 276,059.65 | prost | 348,522.32 | 1.26× | 3/3 |
| large | encode | 31,976.21 | prost | 93,360.73 | 2.92× | 3/3 |

### Prost first

The [second run](prost-first.jsonl) reverses the two drivers.

| Shape | Operation | pbrs ns | Best peer | Peer ns | Peer ÷ pbrs | pbrs wins |
| --- | --- | ---: | --- | ---: | ---: | ---: |
| small | decode | 80.65 | prost | 90.37 | 1.12× | 3/3 |
| small | encode | 15.88 | prost | 28.05 | 1.77× | 3/3 |
| nested | decode | 750.15 | prost | 805.56 | 1.07× | 3/3 |
| nested | encode | 162.18 | prost | 419.86 | 2.59× | 3/3 |
| numbers | decode | 416.50 | prost | 3,651.62 | 8.77× | 3/3 |
| numbers | encode | 69.30 | prost | 4,404.39 | 63.56× | 3/3 |
| strings | decode | 5,021.74 | prost | 5,951.96 | 1.19× | 3/3 |
| strings | encode | 660.64 | prost | 752.77 | 1.14× | 3/3 |
| large | decode | 295,295.54 | prost | 295,481.15 | 1.001× | 2/3 |
| large | encode | 33,808.58 | prost | 88,676.68 | 2.62× | 3/3 |

## Compatibility and controls

[Google's v35.1 runner](conformance.json) passed two required runs
and a recommended run at `3719c40` through Edition 2023. Each passed
5,631 binary and JSON cases and 909 text cases with zero skips.
The [generated tests](../../../tests/repeated_storage.rs) cover
copied and shared messages, edits, split payloads, truncation and
narrowing. The [wire tests](../../../src/packed/wire_tests.rs) check
the actual retained slice, clones, custom codecs and suffix
normalization against scalar decode and encode.

The [signed control](signed.rs) writes five `int32` values including
−1, using `PackedI32::packed_bytes`. [Before](signed-base.json)
and [after](signed-trial.json) matched exactly on instructions, calls
and bytes on both writes with private and shared input. Private input
needed one 15-byte allocation on first write. The other cases needed
none.

The three 256-item [baseline](base-guard.json) and [candidate](trial-guard.json)
controls had equal allocations and syscalls. Their instruction counts
differed by less than 0.01%. The core, storage and runtime tests passed
on Rust 1.85 and 1.100. The isolated cross-version consumer, 34
no-default-feature storage tests and bare-metal `alloc-only` check
passed too. A patch-level API comparison of pbrs with its default
features against `a0848a7` passed 223 checks and skipped 31 with
`cargo-semver-checks` 0.50.0.

## Next measurement

An edited message still takes 7,415 allocation requests with copied
input versus 4,226 for Prost. PK-33b should isolate the read, append
and write phases to see which new buffers account for the gap. Keep
the first and repeated write controls in any follow-up.

## Reproduce

Use the [SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
to set `SX_GRPC_DIR` and build `$GRPC_BENCH_ROOT/bin/codec-prost`.
The [fixture notes](../sx-codec/README.md#reproduce-and-interpret)
explain the reconstructed inputs, the pinned upstream sources and the
lack of independent verification against a direct checkout. Compare
the hashes with direct upstream inputs before submitting any result.

For a local replay, run these commands from the pure-protobuf root.
Only standard shell utilities and Python are needed for the saved data. [prepare.sh](prepare.sh)
uses the [PK-33 helpers](../sx-record-counts/README.md) with the new
operation list, keeping the same proof allocator and sample windows.

```sh
set -euo pipefail
study="$PWD/docs/evidence/sx-record-forward"
work=$(mktemp -d)
bash "$study/prepare.sh" "$work"
python3 -B "$work/report.py" "$study"
python3 -B "$work/report.py" "$study" --times cpu1.jsonl
python3 -B bench/sx/report.py "$study/sx-codec.jsonl"
python3 -B bench/sx/report.py "$study/prost-first.jsonl"
cmp "$study/signed-base.json" "$study/signed-trial.json"
```

For fresh results continue in the same shell. We used a Linux AMD EPYC
9V74 VM, a four-CPU quota, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.
Choose two available CPUs for the custom comparison. SX pins its drivers
to CPU 0. Let all builds and profiles finish before collecting timings.
The [binary hashes](hashes.txt) identify the local builds.

```sh
export CARGO_TARGET_DIR="$work/target"
mkdir -p "$work/public/bin"
cp "$GRPC_BENCH_ROOT/bin/codec-prost" "$work/public/bin/"
for role in base trial; do
  rev=a0848a73a40da03ee61cb5d41d53e251ad7df1e0
  if [ "$role" = trial ]; then rev=3719c402ea88cdcaaa04eddaf84b416d91c9a60c; fi
  git worktree add --detach "$work/src-$role" "$rev"
  (
    cd "$work/src-$role"
    mkdir "$work/$role"
    cargo build --locked --release --manifest-path bench/sx/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/codec-pbrs" "$work/$role/"
    "$work/$role/codec-pbrs" "$SX_GRPC_DIR/codec/data" --check
    bash "$work/build.sh" "$work/$role"
    SIGNED_SOURCE="$PWD" bash "$work/signed/build.sh" "$work/signed/$role"
  )
done
(
  cd "$work"
  for role in base trial; do
    python3 -B measure.py profile "$role" pbrs
    python3 -B flame.py "$role/pbrs-first.cg"
    cp "$role/pbrs.json" "$role.json"
    python3 -B signed/measure.py profile "signed/$role" pbrs
  done
  python3 -B measure.py profile base prost
  cp base/prost.json prost.json
  taskset -c 2 python3 -B measure.py pair base trial times.jsonl
  taskset -c 1 python3 -B measure.py pair base trial cpu1.jsonl
  python3 -B report.py .
  python3 -B report.py . --times cpu1.jsonl
  cp trial/codec-pbrs public/bin/
  export GRPC_BENCH_ROOT="$work/public"
  DRIVERS="codec-pbrs codec-prost" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/sx-codec.jsonl"
  DRIVERS="codec-prost codec-pbrs" REPEAT=3 bash "$SX_GRPC_DIR/run-codec.sh" "$work/prost-first.jsonl"
)
python3 -B bench/sx/report.py "$work/sx-codec.jsonl"
python3 -B bench/sx/report.py "$work/prost-first.jsonl"
git worktree remove "$work/src-base"
git worktree remove "$work/src-trial"
```

The [correctness and control commands](../sx-record-counts/README.md#correctness-and-regression-checks)
also apply here. Use the revisions above for the three 256-item controls.
Keep the optimization only while wire output and mutation semantics
agree and no primary control regresses by more than 1% in instruction
count or allocation requests. Recheck timings on dedicated hardware.
