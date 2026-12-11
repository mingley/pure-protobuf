# Packed integers in generated Rust messages

**Dev-loop results, December 11, 2026.** Validating packed fields got
faster in [`7f03222`](https://github.com/mingley/pure-protobuf/commit/7f03222e9f7b6ea36a364c7864e32f7f81680bbb).
The generated API, field storage and decoder are unchanged. The three
setter experiments below stayed out of the runtime.

**If your handler reads the values, use the full-read rows.** Parsing
checks that the whole field is valid. pbrs can keep the packed wire
until a getter needs the integers. Prost fills a vector while parsing.
The full-read cases sum every value and include dropping the message.
They still miss the 3× target, and Prost wins on varied-width and
negative IDs. The next step is profiling vector growth and decoding on
`readvaried256` and `readwide256`. Keep the parser and error controls.

## Read the results offline

Run these commands from the repository root. They read the
[archived samples](samples/) using Python 3.10+ and need no Rust build.

```sh
proof=docs/evidence/packed-construction-20261211
python3 -B "$proof/measure.py" ten
python3 -B "$proof/measure.py" ten --long
python3 -B "$proof/measure.py" ten --controls
```

The first report shows CPU and wall ratios, Callgrind instructions
(`Ir`), allocation calls and requested bytes. The last column group
below uses Prost in the same candidate binary. All times are median
process CPU in ns per operation. Speedups are medians of paired ratios,
so dividing displayed times can give slightly different numbers.

| Generated operation | Baseline | New | Baseline / new | Prost | Prost / new |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parse 1 ID | 58.11 | 56.72 | 1.02× | 24.78 | 0.44× |
| Parse 16 sequential IDs | 56.60 | 56.35 | 1.01× | 90.70 | 1.61× |
| Parse 16 mixed IDs | 65.89 | 56.39 | 1.17× | 93.17 | 1.66× |
| Parse 256 sequential IDs | 78.47 | 77.91 | 1.01× | 641.88 | 8.24× |
| Parse 256 one-byte IDs | 73.95 | 72.73 | 1.02× | 602.32 | 8.32× |
| Parse 256 two-byte IDs | 83.67 | 82.46 | 1.01× | 683.88 | 8.35× |
| Parse 256 mixed IDs | 383.94 | 148.34 | 2.59× | 719.55 | 4.90× |
| Parse 256 varied IDs | 532.96 | 335.17 | 1.60× | 854.65 | 2.56× |
| Parse 256 negative IDs | 1,302.13 | 303.84 | 4.33× | 1,403.81 | 4.61× |
| Parse and read 256 sequential IDs | 248.49 | 247.03 | 1.01× | 660.02 | 2.68× |
| Parse and read 256 mixed IDs | 886.80 | 650.99 | 1.36× | 737.39 | 1.14× |
| Parse and read 256 varied IDs | 1,529.86 | 1,342.64 | 1.15× | 872.23 | 0.65× |
| Parse and read 256 negative IDs | 3,139.96 | 2,159.64 | 1.45× | 1,413.62 | 0.66× |

**Five of nine parse/drop cases** cleared 3× Prost in every pair in
both timing runs. **Zero of four full reads** did. These are local
observations with both implementations parsing the same valid bytes
into owned messages. They say nothing about gRPC, direct upb, C++,
other architectures, cold starts or percentile latency.

## Why validation changed

The [baseline profile](profiles/parse.svg) attributes 5,036 of 5,768
instructions on the mixed 256-ID parse to the bulk validator.
The [new profile](profiles/mixed.svg) puts it at 1,403 of 2,051.
Both start at a value boundary. If bytes eight and sixteen terminate
values, each half is self-contained. No value can overflow in eight
bytes. If nine bytes continue, checking the tenth byte directly handles
negative integers and rejects overflow. Other inputs retain the scalar
fallback. See the [invariants](../../unsafe-invariants.md#112-classification-soundness-safe-code-shared-by-all-targets).

Against [`affbf1d`](https://github.com/mingley/pure-protobuf/commit/affbf1d6c2405967684b43635f39406b3a1ecdd8),
the [final validator](trials/ten.patch) cut instructions on 256 mixed,
varied and negative IDs by 64%, 38% and 67%. No measured pbrs case
increased instructions, allocated bytes or allocation calls. For example,
mixed parse stayed at two calls and 520 bytes. Reading every mixed ID
still takes nine calls and 4,584 bytes versus Prost's seven and 4,064.

The longer timing run used five times the iterations per cell. It
reproduced the mixed and negative parse gains at 2.59× and 4.31×.
One ID bypasses the bulk loop and stayed at 592 instructions. Its CPU
ratio changed from 1.024× to 0.988×. A separate 32-pair control at
eight times the iterations measured 1.003× (17 wins). Treat this case
as unresolved at the 1% level. Reopen the change on a reproducible
control regression over 1%, any validation divergence, or a failed
conformance gate.

Two [earlier trials](trials/) show why the controls matter. `mask`
only recognized safe eight-byte halves. It slowed negative-ID parsing
in all 16 pairs. `bounds` advanced by counting continuation bits at
the start of each remaining value. It reduced instructions but slowed
varied-ID parsing in all 16 pairs. Both have offline reports using the
same commands with their trial names.

## Why the setters stayed unchanged

The [earlier setter experiment](../packed-setter-layout-20261207/README.md)
showed parser timing was sensitive to the consumer build. We tested
direct initialization and inlining through generated setters. The
[baseline profile](profiles/setter.svg) includes 86 instructions per
16-ID construction in cache initialization. The [pilot](profiles/setter-inline.svg)
removed that work. The separately counted builds still used three
allocation calls and 256 bytes versus one call and 128 bytes for Prost.

| Trial on the previous validator | What changed | Why held |
| --- | --- | --- |
| [inline](trials/inline.patch) | Direct setter initialization and inlining | Parse, append and re-encode lost 8/8 pilot pairs. The pilot used a fixed build order per peer, so use it only for diagnosis. |
| [owned](trials/owned.patch) | Also initialize on mutation and reuse the outer allocation on merge | Constructing 16 IDs fell from 58.14 to 33.53 ns. The longer 256-ID parse rose from 79.59 to 84.34 ns and lost 16/16. |
| [take](trials/take.patch) | Reuse the mutable path and publish only a successful append | Constructing 16 IDs fell from 58.95 to 32.55 ns. The longer 256-ID parse rose from 78.67 to 82.58 ns and lost 14/16. |

Both merge trials reduced two packed runs from six calls to five. In a
[second consumer](../packed-setter-layout-20261207/driver.rs) with sizes
known at compile time, both improved the 16-ID parse in 8/8 pairs
([owned](samples/owned-constant.csv.gz), [take](samples/take-constant.csv.gz)).
Recheck the controls on the new validator before changing storage.
PK-14's large fixed-width encode question is still open.

## Reproduction and scope

- [Inputs](validate.rs) use a deterministic seed of 42. Sequential
  IDs start at zero. Mixed IDs are in 0–255, varied IDs draw from
  7-, 14-, 21- or 28-bit ranges, and negative IDs are in −256 to −1.
  The [setter driver](packed.rs) also checks replacement, clone isolation,
  split segments, append, empty values and malformed wire. Its `rpc8`
  fixture only constructs a message.
- Both drivers use the [pinned proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
  and its two generated implementations. Each process compares decoded
  values and serialized bytes before warming up for 2,048 operations.
  A single `packed_window` symbol marks the measured loop for Callgrind.
  Its unique name is confined to the standalone proof binary.
- Linux 6.18.64, AMD EPYC 9V74 logical CPU 4, Rust 1.100.0, protoc
  35.1, Prost 0.14.4, thin LTO and one codegen unit. Sixteen blocks
  shuffle cases with a fixed seed and reverse peer and build order
  within each pair of blocks. [Build hashes and CPU accounting](samples/runs.json)
  record zero additional cgroup throttles. The single-host results
  include normal scheduling and linker-layout variation.
- Callgrind 3.24.0 counts instructions in the uninstrumented-allocator
  binary at 500 and 1,000 iterations. Subtracting and dividing by 500
  removes fixed window cost. Exact allocator counts come from two
  separate 2,000-operation windows in a counting build. Instrumentation
  can affect compiler allocation elision. Never use its times.

To rebuild one pair on Linux, fetch the base commit and install the
pinned tools, GNU patch and Valgrind with Callgrind. Use an unused
output directory. `CARGO_NET_OFFLINE=true` works with a populated cache.

```sh
bash docs/evidence/packed-construction-20261211/replay.sh ten /tmp/pbrs-validate
```

Replace `ten` with `mask`, `bounds`, `inline`, `owned` or `take` to
inspect another change in isolation. Rebuilds of the pilot use balanced
order. The archived pilot preserves the original eight blocks.
The longer setter controls use ten times the iterations and pbrs only.

## Correctness checks

The [v35.1 conformance report](conformance.json) covers the implementation
at `7f03222` through Edition 2023. Both required passes and recommended
enforcement each passed 5,631 binary/JSON and 909 text cases. We reused
the pinned Google runner with SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`
against the debug conformance binary. The shared consumer ran 248 tests
across 19 upstream suites and one local regression suite with seven
documented exclusions. [Generated overflow coverage](../../../tests/runtime.rs)
was extended in `ab7bca6` and tested on stable and Rust 1.85.

```sh
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib -- -D warnings
./scripts/test-rust-out-shared.sh --offline
```

For a fresh release-mode runner build use [the conformance script](../../../scripts/conformance.sh).
The Cortex-M result is compile-only. Arm execution, Miri, the full
differential campaign, dedicated-host claims and release qualification
remain separate checks.
