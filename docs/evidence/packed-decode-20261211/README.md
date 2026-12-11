# Reading packed integer fields

**Dev-loop results for PK-04b, December 11, 2026.** On one Linux host,
parsing and reading all 256 negative IDs took 1,473 ns, down from
2,175 ns. Counted allocation calls fell from nine to four. The faster
Prost control was still about 2% ahead. **None of 11 full reads reached
3× Prost in every pair.** All measurements here use generated Rust types.

## Recheck the results without building

From the repository root, run these commands with Python 3.10 or newer.

```sh
proof=docs/evidence/packed-decode-20261211
python3 -B "$proof/compare.py" "$proof/samples/reserve-main.csv.gz"
python3 -B "$proof/compare.py" "$proof/samples/reserve-long.csv.gz" --long
```

Read the last table in each report for the conservative comparison. The
unchanged Prost code timed differently in the two linked binaries.
For example, on 256 mixed IDs the same-binary comparison was 1.22×.
Using the faster Prost time in each pair gave 1.10×. Both comparisons
are included to make that sensitivity visible.

## Generated full reads

Each operation parses the same byte slice to an owned message, sums
every ID and drops the message. The CPU columns are medians in ns per
operation. Ratios are medians of paired CPU times. Above 1× favors
the new pbrs. Allocation columns count calls per operation in a
separate build.

| Input | pbrs before | pbrs after | Before / after | Faster Prost / after | Calls before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 negative | 78.11 | 76.32 | 1.02× | 0.32× | 3 → 3 |
| 2 negative | 88.42 | 86.28 | 1.02× | 0.33× | 3 → 3 |
| 16 negative | 248.29 | 210.85 | 1.18× | 0.65× | 5 → 5 |
| 256 negative | 2,174.50 | 1,473.14 | 1.47× | 0.98× | 9 → 4 |
| 256 in −256 to −1 | 2,207.40 | 1,459.67 | 1.51× | 0.99× | 9 → 4 |
| 256 short and negative | 1,390.64 | 1,174.57 | 1.18× | 0.75× | 9 → 4 |
| 256 mixed, one or two bytes | 670.69 | 622.94 | 1.08× | 1.10× | 9 → 5 |
| 256 varied, one to four bytes | 1,402.15 | 1,089.67 | 1.29× | 0.77× | 9 → 4 |
| 256 one-byte values | 225.96 | 217.41 | 1.04× | 2.89× | 7 → 6 |
| 256 two-byte values | 291.35 | 282.76 | 1.04× | 2.45× | 8 → 5 |
| 256 sequential IDs | 256.51 | 238.26 | 1.06× | 2.78× | 7 → 5 |

A second capture with five times the iterations measured 1.48× the
previous pbrs speed on negative IDs and 1.28× on varied IDs. Both
improved in all 16 pairs in both runs. Tiny changes are inconclusive.
No measured instruction, allocation or requested byte count increased.
The three parse/drop controls skip getters and remain separate. The
[validation experiment](../packed-construction-20261211/README.md)
explains why skipping reads matters.

## What changed

The [baseline profile](profiles/base.svg) spent 29,440 of 49,110
Callgrind instructions on the slow scalar decoder for 256 negative
IDs. The [selected version](profiles/reserve.svg) spent 115 of 29,522
there. The continuation mask already tells the bulk loop when two,
three, four or ten bytes form a complete value. The ten-byte path
accepts only 0 or 1 in the last byte. On error the scalar decoder sees
the first invalid value and the valid prefix remains intact.

For a fresh vector with over 160 bytes to decode, the runtime uses
the minimum number of elements in a valid run to skip early growth
steps. It rounds up to a power of two and caps the initial request at
128 elements. This can request up to 1 KiB for 64-bit values before
a direct decoder reports malformed input. Generated parsing validates
first. A large result can still grow. Existing capacity is respected.

**Remaining cost.** For 256 negative IDs, pbrs requested 5,760 bytes
against Prost's 4,064, even with fewer calls. Profile the wire copy and
the remaining decode loop on short/negative blends. Keep storage reuse,
malformed input, mixed widths and short reads as controls. Five- through
nine-byte inputs have correctness coverage but lack isolated timings.


## Which versions held up?

All four trials start from `36a8ca52811bf311f16faa10e5005fa5f54fe58f`.
Use each patch independently. The checks for landing were agreement
with the scalar decoder, compatibility, and no repeatable CPU regression
over 1% on the controls.

| Trial | Change | Outcome |
| --- | --- | --- |
| [direct](direct.patch) | Decode two and ten bytes using the mask | 1.67× on 256 negative IDs. Varied IDs took 1,448 ns, up from 1,430 ns, winning only 4/16 pairs. Stopped before a longer run. |
| [widths](widths.patch) | Also handle three and four bytes | In the longer run mixed IDs went from 650 to 667 ns and won 2/16 pairs. |
| [last](last.patch) | Start with the terminator and check for ten bytes after two | The longer two-byte control rose from 292 to 304 ns and lost every pair. |
| [reserve](reserve.patch) | Also bound the initial allocation | Selected. The same two-byte control improved from 294 to 284 ns in the longer run. |

## Rebuild a pair

Use a Linux checkout with the base commit available, Rust 1.100.0,
protoc 35.1, Python 3.10+, GNU patch and Valgrind 3.24.0 with Callgrind.
Choose a new output directory. A populated Cargo cache lets you set
`CARGO_NET_OFFLINE=true`.

```sh
bash docs/evidence/packed-decode-20261211/replay.sh reserve /tmp/pbrs-packed-read
```

- The script builds the [proof consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
  with Prost 0.14.4 and pbrs in the same release binary, using thin LTO
  and one codegen unit. It verifies the combined consumer source hash.
  The production decoder in the selected patch matches
  [`4ccd57d`](https://github.com/mingley/pure-protobuf/commit/4ccd57da115a84278ae822293f1e18359133c6c3).
  That commit also adds the tests.
- The [additional inputs](inputs.patch) extend the
  [previous harness](../packed-construction-20261211/README.md).
  For `negative`, the high word is the seeded generator state with
  the sign bit set and the low word is the bit-reversed state.
  The `blend` case mixes one such negative with three values in
  0–255. The original `wide` case covers −256 to −1.
  Each process verifies all decoded values and serialized bytes before
  warming up for 2,048 operations. Both consumers sum with release-mode
  wrapping arithmetic.
- Measurements ran on AMD EPYC 9V74 logical CPU 4, Linux 6.18.64.
  Each of 16 blocks shuffled the cases on a deterministic schedule,
  reversing peer and build order every other block. The
  [binary hashes and CPU accounting](samples/runs.json) show no
  additional cgroup throttling. The CSV files include process CPU and
  elapsed time. Use `--long` for the longer CPU and wall samples.
- Callgrind counts simulated instructions inside `packed_window`.
  Subtract the 500-operation count from the 1,000-operation count
  and divide by 500. The [before](profiles/base.json) and
  [after](profiles/reserve.json) profiles show the 1,000-operation
  call trees. Ignore their single timing samples for comparisons.
  A separate counting allocator measures calls and requested bytes in
  two 2,000-operation runs. These counts can reflect compiler differences
  between builds and do not measure peak memory.

## Correctness and limits

The [mask rules and test anchors](../../unsafe-invariants.md#112-classification-soundness-safe-code-shared-by-all-targets)
cover all seven integer and boolean codecs. The local differential
campaign compared 17,843,009 inputs with no divergence.
The [conformance report](conformance.json) uses the clean implementation
commit above, its debug binary and the cached v35.1 Google runner
(SHA-256 `a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`).
Two required passes and one with recommended enforcement each passed
5,631 binary/JSON and 909 text cases through Edition 2023 with no skips.
The shared consumer passed 248 tests in 19 upstream suites and one
local regression suite, with five files and two scoped cases excluded.

```sh
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
```

Use [the conformance script](../../../scripts/conformance.sh) to rebuild
the runner for a release-mode check. The embedded check was compile-only.
Arm execution, Miri, hardware counters, dedicated-host replication,
gRPC performance and release qualification remain separate.
