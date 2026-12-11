# Decoding two packed integers per window

**PK-04e · local dev-loop · December 11, 2026.** If you parse a message
and read all 256 packed `int64` IDs, mixing five- to nine-byte values,
the [paired decoder](https://github.com/mingley/pure-protobuf/commit/8e5f538c54b25667e09ac9256dcc87b1a6d9f2b2)
used about **20% less CPU time** than `b380fa6` on one x86-64 Linux host.
The speed ratio was 1.24–1.25× across three captures. It won all 48
pairs. Eight-byte IDs reached 1.36×. No change to generated code or
application code is needed.

**Prost is still faster for most full reads here.** For the mixed wide
list, the ratio of Prost CPU time to the new pbrs CPU time was
**0.57–0.58×**. Parsing and dropping those messages reached 1.71–1.73×
because pbrs can defer decoding the list. None of the 18 full-read
cases reached 3× Prost in every pair.

- [Choose an operation](../packed-wide-reads-20261211/README.md#pick-the-case-that-matches-your-application)
  to distinguish parsing, the first full read and a cached getter.
- [Replay the samples](#replay-the-samples) with Python or
  [rebuild the binaries](#rebuild-the-binaries) to try a new input.
- [Next experiment](#what-to-try-next) covers a drop in allocation calls
  when a list grows by just one ID.

## Results for generated consumers

The [cursor patch](cursor.patch) keeps the usual push into the output
vector in the caller. It passes the buffer and position to the wide
decoder so that loads specific to wide values stay out of the common
short paths. The [profile](profiles/cursor.svg) shows **30,152 simulated
instructions** for a mixed wide read, down 29% from 42,664. In the
[raw data](samples/cursor-main.csv.gz), pbrs still requested 4,968
bytes in four allocation calls per operation. Prost 0.14.4 requested
4,064 bytes in seven calls.

Each consumer verifies all decoded values and serialized bytes on the
same input before timing. Each `read` case parses a fresh owned message
and sums all the IDs. `cachedlarge256` sums a list that has already been
decoded. The other four cases parse and drop the message.

The first two columns after the case show median process CPU time in ns
in the first capture. Ratios are medians of paired times. Each group of
three ratios shows the initial run and two runs with four times as many
iterations. Base/new compares the old and new pbrs. Prost/new divides
the faster Prost time from each pair of binaries by the new pbrs time.
Higher is better for the new pbrs. The last column counts pairs meeting
the 3× Prost goal.

| Case | Base ns | New ns | Base/new | Long | Repeat | Prost/new | Long | Repeat | At 3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parse1` | 57.0 | 56.8 | 1.00× | 1.01× | 1.01× | 0.41× | 0.42× | 0.42× | 0/48 |
| `parse256` | 77.7 | 77.2 | 1.00× | 1.00× | 1.00× | 8.31× | 8.30× | 8.38× | 48/48 |
| `negative256` | 209.3 | 210.3 | 0.99× | 1.00× | 1.00× | 6.65× | 6.64× | 6.67× | 48/48 |
| `large256` | 656.9 | 654.1 | 1.00× | 1.00× | 1.00× | 1.73× | 1.71× | 1.73× | 0/48 |
| `cachedlarge256` | 41.4 | 26.3 | 1.58× | 1.54× | 1.54× | 0.79× | 0.77× | 0.78× | 0/48 |
| `readnegative1` | 74.3 | 74.7 | 0.99× | 1.01× | 0.99× | 0.31× | 0.31× | 0.32× | 0/48 |
| `readnegative16` | 202.7 | 214.8 | 0.95× | 1.01× | 1.01× | 0.64× | 0.68× | 0.68× | 0/48 |
| `readnegative256` | 1,386.0 | 1,358.2 | 1.01× | 1.01× | 1.02× | 1.04× | 1.05× | 1.05× | 0/48 |
| `readparse256` | 235.1 | 222.9 | 1.06× | 1.03× | 1.05× | 2.97× | 2.93× | 2.96× | 11/48 |
| `readones256` | 215.2 | 205.6 | 1.05× | 1.04× | 1.05× | 3.02× | 2.96× | 2.95× | 19/48 |
| `readpairs256` | 280.9 | 269.8 | 1.04× | 1.05× | 1.05× | 2.61× | 2.58× | 2.60× | 0/48 |
| `readmixed256` | 596.6 | 576.8 | 1.03× | 1.02× | 1.01× | 1.28× | 1.29× | 1.27× | 0/48 |
| `readvaried256` | 1,004.1 | 995.0 | 1.02× | 1.01× | 1.01× | 0.86× | 0.86× | 0.87× | 0/48 |
| `readblend256` | 1,086.8 | 1,087.1 | 1.00× | 1.00× | 1.00× | 0.81× | 0.82× | 0.81× | 0/48 |
| `readrange256` | 1,941.1 | 1,684.9 | 1.15× | 1.14× | 1.16× | 0.64× | 0.63× | 0.64× | 0/48 |
| `readlarge2` | 85.8 | 85.0 | 1.01× | 1.01× | 1.00× | 0.31× | 0.31× | 0.31× | 0/48 |
| `readlarge16` | 266.0 | 243.1 | 1.11× | 1.10× | 1.10× | 0.51× | 0.51× | 0.51× | 0/48 |
| `readlarge256` | 2,513.6 | 2,024.2 | 1.24× | 1.24× | 1.25× | 0.58× | 0.57× | 0.58× | 0/48 |
| `readfive256` | 2,199.7 | 1,898.2 | 1.15× | 1.16× | 1.16× | 0.48× | 0.48× | 0.48× | 0/48 |
| `readsix256` | 2,486.3 | 2,131.6 | 1.17× | 1.16× | 1.17× | 0.49× | 0.49× | 0.49× | 0/48 |
| `readseven256` | 2,490.3 | 2,061.6 | 1.21× | 1.23× | 1.23× | 0.55× | 0.55× | 0.55× | 0/48 |
| `readeight256` | 2,032.9 | 1,500.5 | 1.36× | 1.36× | 1.36× | 0.79× | 0.80× | 0.79× | 0/48 |
| `readnine256` | 2,249.5 | 2,120.0 | 1.07× | 1.06× | 1.06× | 0.64× | 0.64× | 0.64× | 0/48 |

The unchanged cached getter varied substantially between builds.
Do not attribute its timing difference to the new decoder. The
base/new ratios for one negative ID were 0.993×, 1.011× and 0.989×.
This is a short scalar input with unchanged instruction counts.
Small differences in either direction are inconclusive.

## Why this implementation?

| Patch | How it handles the two values | Decision |
| --- | --- | --- |
| [adjacent](adjacent.patch) | Pass a fixed-size chunk and append both values inside the helper | Held. Mixed wide reads improved 1.32×, but two-byte reads needed 7.5% more instructions. |
| [shared](shared.patch) | Return both values from one helper shared across codecs | Held. Two-byte reads needed 8.1% more instructions and mixed short reads lost 15 of 16 CPU pairs. |
| [slice](slice.patch) | Pass the remaining slice and append both values in the helper | Held. Recovered the two-byte path, but mixed short and negative IDs lost 29 of 32 pairs. |
| [cursor](cursor.patch) | Advance the cursor inside the helper and return the last value to the caller | Selected. No measured instruction or allocation regression in the primary cases. Neither longer run repeated the first 16-negative-ID loss. |

On this build, disassembling the first two trials showed extra loads
between mask extraction and the test for single-byte values. Passing a
slice or cursor removed those loads. Inspect `bulk_decode_varints` with
`objdump -Cd` on the release timing binaries to check another build.

### A separately linked consumer

A [smaller binary](negative.rs) keeps the same negative IDs and
preflight checks and times only pbrs. It links without the Prost timing
path. It checks whether observed regressions persist when the linked
code changes. Each ratio below is the median of 16 base/trial CPU
pairs for 256 negative IDs.

| Trial | Parse/drop | Parse and sum |
| --- | ---: | ---: |
| adjacent | 0.9265× | 0.9847× |
| slice | 1.0001× | 0.9877× |
| cursor | 0.9943× | 0.9948× |

## What to try next

Reading 16 negative IDs took 200 ns with **five** allocation calls.
Reading 17 took 154 ns with **three** calls. Both versions exhibit
this change in the [size sweep](samples/cursor-sizes.csv.gz). The
decoder starts reserving space for a fresh vector above 160 encoded
bytes. The 17-ID example requested more bytes in total, 552 versus
512. These figures give a reason to test the reserve threshold.
They do not establish that a lower one improves all cases.

The first run for 16 negative IDs rose from 203 to 215 ns. Two longer
runs and the size sweep had paired ratios of 1.012×, 1.007× and
1.002× with the same 3,321 instructions per operation. Keep all those
observations. The reserve rule is unchanged. Measure the 8–17 ID
cases, short values and malformed inputs before changing it. Keep the
1% non-regression gate on primary codec cases. Repeat the wide-read
measurements on Arm before making a portability claim.

## Why two at a time?

The [previous study](../packed-wide-reads-20261211/README.md) found that
235 of 255 adjacent pairs in the wide fixture fit in a 16-byte window.
Those pairs overlap. Processing the actual sequence from left to right
gives 124 disjoint pairs and eight single values. That allows 132 window
visits to decode all 256 IDs. The hypothesis was that using one mask for
both values would cut the cost of materializing a generated packed list
without changing validation, the generated API or the wire format.

The [baseline profile](profiles/base.svg) accounts for 42,664 simulated
instructions per full read. The bulk decoder used 36,460, including
20,982 in the scalar fallback. Validation used 4,307 instructions.
These are local development measurements on one host.

## What can go wrong?

Each continuation bit in the mask corresponds to one byte. A clear bit
ends a value. Inverting the mask and clearing its lowest set bit finds
the next terminator. The count of trailing zeros on an empty 16-bit mask
is 16. Adding one gives 17, outside the window. It must never count as
a complete second value.

- The caller has already handled widths one through four and valid
  ten-byte values. If the first terminator is past byte nine, the value
  overflows. Reject it before appending anything.
- A second value can share the window only when its last byte is in
  the window and its width is at most nine. Otherwise consume the first
  value alone. The next pass or the scalar tail handles the remaining
  value, including tenth-byte range checks.
- Little-endian arithmetic compacts adjacent seven-bit payloads into
  14-bit pairs and 28-bit groups. A final mask removes all following
  bits. The maximum shift for this mask is 63.
- `packed_decode_checks_both_terminators_in_each_window` compares
  every packed integer and boolean codec with the scalar reference.
  It crosses five first widths, ten second widths, five possible final
  bytes and five cut points, checking the partial result on errors.

## Replay the samples

Run these commands at the repository root with Python 3.10 or newer.
Each report checks that the capture contains the expected measurements.

```sh
proof=docs/evidence/packed-pairs-20261211
report=docs/evidence/packed-wide-reads-20261211/measure_reads.py
python3 -B "$report" "$proof/samples/cursor-main.csv.gz"
python3 -B "$report" "$proof/samples/cursor-long.csv.gz" --long
python3 -B "$report" "$proof/samples/cursor-recheck.csv.gz" --long
python3 -B "$proof/negative.py" "$proof/samples/cursor-negative.csv.gz"
python3 -B "$proof/sizes.py" "$proof/samples/cursor-sizes.csv.gz"
```

## Rebuild the binaries

Use Linux with Rust 1.100.0, protoc 35.1, GNU patch, Python 3.10+ and
Valgrind 3.24.0 with Callgrind. Choose a new output directory and use
`CARGO_NET_OFFLINE=true` if dependencies are already cached.

```sh
bash docs/evidence/packed-pairs-20261211/replay.sh cursor /tmp/pbrs-paired
```

The [script](replay.sh) extracts `b380fa698de7b4bf8dd2ddfcd10ba9f2673f5c63`
and applies the selected patch. Choose `adjacent`, `shared`, `slice`
or `cursor`. It verifies both consumer sources and builds the
[locked proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
with thin LTO and one codegen unit. Each patch has a main capture.
We kept longer captures for `slice` and `cursor`, a second long run
and the size sweep for `cursor`, and the separate negative-ID binary
for `adjacent`, `slice` and `cursor`.

The [measurement harness](../packed-construction-20261211/measure.py)
uses 2,048 warmups, 16 timing blocks per capture, deterministic case
shuffles and alternating peer and build order. Each binary contains
both implementations. A separate build measures allocation calls and
requested bytes. The Callgrind results subtract a 500-operation window
from a 1,000-operation window and divide by 500. Profile trees use the
longer window. Use paired times from the CSV files in place of single
samples in the profiles. See the [base](profiles/base.json) and
[paired](profiles/cursor.json) trees and [binary hashes](samples/runs.json).

The local host ran Linux 6.18.64 on AMD EPYC 9V74, logical CPU 4.
None of the captures recorded cgroup throttling. Simulated instructions
and timing samples from a single host do not establish hardware counter
results, end-to-end RPC performance or deployment readiness.

## Compatibility checks

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
```

The selected patch passed 274 stable tests, 235 MSRV tests and
17,843,009 differential inputs. A [generated ZigZag test](../../../tests/runtime.rs)
checks a second terminator at offsets 15, 16, 17 and 18, counting from
one. The original generated consumer passed 248 tests across 19 upstream
suites and a local suite. Five file exclusions and two scoped exclusions
remain. The embedded target was compile-only. No new unsafe code was
added. Miri, Arm execution and release qualification were outside this run.

The [conformance report](conformance.json) uses the native debug
binary at `8e5f538` and a cached Google v35.1 runner with SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`.
Both required runs and the recommended run each passed 5,631 binary/JSON
and 909 text cases through Edition 2023 with zero skips. The
[release conformance script](../../../scripts/conformance.sh) builds
a fresh runner.
