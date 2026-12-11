# Reading packed integers across five to nine bytes

**PK-04d · dev-loop · December 11, 2026.** Reading all 256 packed IDs takes
about **2.5 µs of CPU** in pbrs on this five- to nine-byte fixture.
The ratio of Prost CPU time to pbrs CPU time was **0.46×** in the
longer capture. Parsing the same bytes and dropping the message
reached 1.73×. Reading an already decoded list reached 0.70×.
**None of 18 fresh full-read cases reached 3× in every pair.**

**Decision.** Keep the existing decoder. Six patches reduced the
instruction count on mixed wide reads, but none cleared the
[project's regression gate](../../plan/world-class/README.md#scoreboard).
The new tests cover the current runtime.

## What to try next

Keep the [word trial](word.patch) as a reference. It improved mixed wide
reads in all 32 pairs. On this fixture **235 of the 255 adjacent
pairs** fit in 16 bytes. Try using
one continuation mask to decode two complete values in the same
window. First count eligible pairs on representative data. A second
value may cross the boundary, so keep the single-value path and scalar
tail. Check overflow and partial output after each value. Stop if
parse/drop, short reads, negative IDs or cached reads regress by over
1%.

Reproduce the adjacent-pair count for the seed and width formula in
[the fixture](inputs.patch). Pairs here can overlap.

```python
state, widths = 42, []
for _ in range(256):
    state = (1664525 * state + 1013904223) & 0xffffffff
    widths.append(5 + (state >> 8) % 5)
assert sum(a + b <= 16 for a, b in zip(widths, widths[1:])) == 235
```

Before attributing the negative-ID result to the decoder, compare a
second independently linked consumer on the same input. Keep the
original negative-ID case. Validate byte-for-byte equality and report
instruction counts, allocations, CPU and elapsed time in both builds.
The [earlier study](../packed-boundaries-20261211/README.md) has a
different driver. Comparing its absolute times with these would confound
the runtime change and the consumer change.

## What to expect from the current runtime

The table uses the `word` experiment because it measures both the
unchanged runtime at `92db3a2` and the proposed change in two sets of
16 paired blocks. CPU columns are medians in ns per operation in the
first capture. Ratios are medians of paired times. In the two **Prost**
columns, we divide the faster of the two Prost times by **the unchanged
pbrs time** in that pair. Values above 1× favor pbrs. The last column
counts pairs reaching 3× Prost across both captures.

| Case | Current CPU | Trial CPU | Current / trial | Longer | Prost / current | Longer | At 3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parse1` | 58.1 | 58.8 | 1.01× | 1.01× | 0.41× | 0.41× | 0/32 |
| `parse256` | 76.8 | 77.4 | 0.99× | 1.00× | 8.60× | 8.33× | 32/32 |
| `negative256` | 211.8 | 226.7 | 0.94× | 0.94× | 6.80× | 6.75× | 32/32 |
| `large256` | 671.0 | 668.3 | 1.01× | 1.00× | 1.72× | 1.73× | 0/32 |
| `cachedlarge256` | 27.2 | 26.7 | 1.04× | 1.04× | 0.72× | 0.70× | 0/32 |
| `readnegative1` | 75.2 | 76.0 | 0.99× | 1.01× | 0.32× | 0.32× | 0/32 |
| `readnegative16` | 203.5 | 204.0 | 1.00× | 1.00× | 0.69× | 0.68× | 0/32 |
| `readnegative256` | 1,361.2 | 1,402.7 | 0.97× | 0.99× | 1.06× | 1.06× | 0/32 |
| `readparse256` | 228.1 | 226.0 | 1.01× | 0.99× | 3.02× | 3.05× | 23/32 |
| `readones256` | 209.9 | 210.6 | 0.99× | 0.99× | 3.13× | 3.02× | 26/32 |
| `readpairs256` | 274.3 | 271.6 | 1.00× | 1.01× | 2.66× | 2.59× | 1/32 |
| `readmixed256` | 581.9 | 579.2 | 1.01× | 1.01× | 1.33× | 1.32× | 0/32 |
| `readvaried256` | 1,001.5 | 998.9 | 1.00× | 1.00× | 0.87× | 0.86× | 0/32 |
| `readblend256` | 1,113.7 | 1,118.4 | 0.98× | 1.00× | 0.84× | 0.82× | 0/32 |
| `readrange256` | 1,933.2 | 1,788.3 | 1.09× | 1.10× | 0.56× | 0.56× | 0/32 |
| `readlarge2` | 88.5 | 84.7 | 1.05× | 1.03× | 0.31× | 0.31× | 0/32 |
| `readlarge16` | 264.6 | 250.6 | 1.06× | 1.07× | 0.47× | 0.47× | 0/32 |
| `readlarge256` | 2,567.3 | 2,284.7 | 1.11× | 1.13× | 0.46× | 0.46× | 0/32 |
| `readfive256` | 2,239.1 | 2,108.4 | 1.05× | 1.05× | 0.46× | 0.46× | 0/32 |
| `readsix256` | 2,579.3 | 2,351.4 | 1.09× | 1.08× | 0.42× | 0.43× | 0/32 |
| `readseven256` | 2,483.9 | 2,296.4 | 1.09× | 1.09× | 0.46× | 0.46× | 0/32 |
| `readeight256` | 2,082.0 | 1,762.0 | 1.18× | 1.18× | 0.63× | 0.63× | 0/32 |
| `readnine256` | 2,351.7 | 1,922.8 | 1.23× | 1.22× | 0.59× | 0.59× | 0/32 |

## What the six trials tell us

The [original profile](profiles/base.svg) attributes 20,982 of 42,664
simulated instructions per `readlarge256` to `decode_varint_slow` inside
the bulk loop. Validation accounts for another 4,307. We tested whether
reconstructing each complete payload with a known width could improve
A3/A5 full reads without moving validation to the getter.

| Trial | Implementation | Result against the original pbrs |
| --- | --- | --- |
| [switch](switch.patch) | Dispatch to one decoder per width | 27% fewer instructions on mixed wide reads. That capture recorded cgroup throttling, so exclude its times from decisions. |
| [pairs](pairs.patch) | Combine adjacent 7-bit groups into 14, 28 and then 56 bits | 32% fewer instructions on mixed wide reads. Two-byte reads needed 7.6% more instructions and lost all 16 CPU pairs. |
| [gather](gather.patch) | Gather nine payloads with a loop and mask off later values | Five-byte reads rose from 2,215 to 2,443 ns. They lost all 16 pairs despite 20% fewer instructions. |
| [separate](separate.patch) | Share the pair decoder through an out-of-line function taking the chunk, mask and cursor | Mixed wide reads improved 1.10×. Mixed short reads lost all 16 pairs. The compiled bulk loop grew from 1,799 to 1,927 bytes in this consumer. |
| [word](word.patch) | Derive the width from the first eight bytes in a helper taking the buffer and cursor | Mixed wide reads improved 1.13× in longer windows. Negative-ID parsing lost 30 of 32 pairs. |
| [view](view.patch) | Start the same helper with the checked 16-byte chunk | Mixed wide reads won 32/32 pairs. Mixed short reads lost 30/32 and negative reads lost 31/32 at 256 values. |

The [word profile](profiles/word.svg) shows the new helper at 14,025
instructions per mixed wide read. The complete operation fell to 35,707.
The validator's 285 compiled bytes were identical across the two binaries,
yet parsing negative IDs rose from 209 to 222 ns in the longer capture.
We do not know the cause. Changes in code layout can affect measurements
of unmodified paths.

The [original](profiles/base.json) and [word](profiles/word.json) profiles
cover the same 256 values. Both versions requested 4,968 bytes in four
allocations for each full read. Prost requested 4,064 bytes in seven.
The full-read CPU time of the unchanged Prost code differed by about
20% between those binaries. The conservative peer comparison in the
table avoids crediting pbrs for a slower peer. The report also shows
the same-binary ratios and elapsed time.

## Pick the case that matches your application

`readlarge256` means parse a fresh message with 256 packed `int64` values,
visit every value through the generated getter and compute a wrapping sum.
Start here for a service that uses the whole list. For a service that
might ignore a field, compare `large256` separately. The parse/drop test
allows pbrs to defer decoding. `cachedlarge256` times only the sum after
the first read. Each generated implementation first checks its output
values and serialized bytes against the same fixture.

- The [input extension](inputs.patch) uses seed 42. `large` mixes widths
  five to nine. `range` mixes all ten widths. Both set the high group
  to force the selected width. The five individual widths come from
  [the validator study](../packed-boundaries-20261211/inputs.patch).
- `negative` uses ten-byte IDs. `blend` interleaves them with short
  IDs. `parse` uses sequential IDs starting at zero. The other short
  inputs follow the [earlier full-read study](../packed-decode-20261211/README.md).
- Change the distribution in the generated driver's `input` function
  for a local experiment. Keep the same driver for both builds. Record
  the new source hash separately and avoid combining results across inputs.

## Reproduce the measurements

Start at the repository root. Reading [the samples](samples/runs.json)
only needs Python 3.10 or newer.

```sh
proof=docs/evidence/packed-wide-reads-20261211
python3 -B "$proof/measure_reads.py" "$proof/samples/word-main.csv.gz"
python3 -B "$proof/measure_reads.py" "$proof/samples/word-long.csv.gz" --long
```

To rebuild, use Linux, Rust 1.100.0, protoc 35.1, GNU patch, Python and
Valgrind 3.24.0 with Callgrind. Use a new output directory. With cached
crates, set `CARGO_NET_OFFLINE=true`. Substitute another patch name to
test a different implementation.

```sh
bash docs/evidence/packed-wide-reads-20261211/replay.sh word /tmp/pbrs-wide
```

The [script](replay.sh) extracts `92db3a21931acae91b12f13f631b64b6228bf44d`
and applies each candidate independently. It verifies the driver hash
and uses the [locked consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
with thin LTO and one codegen unit. Every binary contains both pbrs
and Prost 0.14.4. The [measurement loop](../packed-construction-20261211/measure.py)
warms up 2,048 operations and alternates peer and build order. Case
order is shuffled deterministically. The longer run quadruples each
timing window. CPU and elapsed time use the ordinary release build.
Allocation calls and requested bytes use a separate counting build.
Callgrind counts simulated instructions by subtracting the 500-operation
window from the 1,000-operation window and dividing by 500. Use the
paired samples for timings. Ignore the single timing values recorded
with the call trees.

These local dev-loop numbers cover one Linux x86-64 host, an AMD EPYC
9V74 on logical CPU 4. Host noise and code layout can affect both
libraries. They cannot establish hardware counter results, portable
rankings or gRPC throughput and latency.

## Compatibility checks

The [regression tests](https://github.com/mingley/pure-protobuf/commit/e98db0396484cb9f8b6b27abc60f174aba429ca6)
cover all seven packed varint codecs against a scalar reference.
They check every truncation point and the values emitted before a bad
tenth byte. The [generated-message test](../../../tests/runtime.rs)
reads adjacent wide IDs followed by a second 16-byte run with a
non-minimal zero, a negative ID and 127. It checks order and canonical
serialization. The [safety notes](../../unsafe-invariants.md#113-test-anchors)
identify both tests.

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
```

The [conformance report](conformance.json) covers the debug binary at
`e98db03`, using the cached Google v35.1 runner with SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`.
Two required passes and one enforcing recommended behavior each passed
5,631 binary/JSON and 909 text cases through Edition 2023 with zero
skips. The [release-mode script](../../../scripts/conformance.sh)
builds a fresh runner.

The production decoder is unchanged. Stable Rust passed 272 tests.
The generated shared consumer passed 248 tests in 19 upstream suites
and one local suite with five file exclusions and two scoped exclusions.
Rust 1.85 passed 233 tests. The embedded target was compile-checked.
The differential campaign checked 17,843,009 inputs against the scalar
reference with no divergence.

All trials checked both generated consumers on every timed input. The
`word` and `view` patches also passed the stable tests and Clippy before
being put aside. The compatibility report applies to the unchanged
runtime. This study did not run Arm binaries, Miri, transport tests or
a release qualification.
