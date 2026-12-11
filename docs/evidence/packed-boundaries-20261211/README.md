# Validating packed integers across byte boundaries

**PK-04c · local dev-loop measurements · December 11, 2026.** On one
Linux host, parsing 256 nine-byte integers improved 3.59× against the
previous pbrs. Reading all the values improved 1.38× in the longer run.
Against Prost 0.14.4, that same input reached **4.47× for parsing and
0.62× for a full read**. The cost of reading values still matters for
applications that use the contents of a message.

Seven of 14 parse/drop cases reached 3× Prost in all 32 pairs.
**None of 14 full reads did.** Sequential IDs reached that threshold
in 15 pairs and one-byte IDs in 17. The strongest remaining losses
include reading one negative ID and reading five- or six-byte IDs.

## Read the archived data

Run these commands from the repository root with Python 3.10 or newer.
Substitute any trial name from the table below for `runs`. Use
`--long` only on files ending in `-long.csv.gz`.

```sh
proof=docs/evidence/packed-boundaries-20261211
python3 -B "$proof/measure_reads.py" "$proof/samples/runs-main.csv.gz"
python3 -B "$proof/measure_reads.py" "$proof/samples/runs-long.csv.gz" --long
```

### Generated results

Both implementations parse the same bytes into a fresh owned message.
The first 14 cases drop it immediately. The remaining 14 read every
value through the generated bindings before dropping it. pbrs can defer
decoding until the first read. Compare the two groups separately.

CPU columns are medians in nanoseconds per operation. Speed ratios are
medians of paired times. The two Prost columns use the faster peer in
each pair. The last column counts pairs at or above 3× that peer across
the two captures.

| Input | Base CPU | Trial CPU | Base / trial | Longer | Prost / trial | Longer | At 3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parse1` | 58.5 | 57.5 | 1.00× | 0.99× | 0.42× | 0.42× | 0/32 |
| `parse16` | 57.4 | 57.0 | 1.02× | 1.00× | 1.60× | 1.61× | 0/32 |
| `parse256` | 77.5 | 78.9 | 1.00× | 1.00× | 8.48× | 8.31× | 32/32 |
| `ones256` | 75.1 | 73.5 | 1.00× | 1.00× | 8.42× | 8.36× | 32/32 |
| `pairs256` | 86.0 | 83.5 | 1.04× | 1.02× | 8.49× | 8.34× | 32/32 |
| `mixed256` | 150.7 | 126.6 | 1.21× | 1.20× | 5.95× | 5.80× | 32/32 |
| `varied256` | 338.9 | 264.8 | 1.29× | 1.29× | 3.30× | 3.25× | 31/32 |
| `five256` | 772.4 | 561.0 | 1.40× | 1.38× | 1.66× | 1.66× | 0/32 |
| `six256` | 871.0 | 799.5 | 1.09× | 1.09× | 1.33× | 1.33× | 0/32 |
| `seven256` | 970.2 | 673.4 | 1.46× | 1.44× | 1.68× | 1.67× | 0/32 |
| `eight256` | 164.6 | 160.2 | 1.02× | 1.03× | 7.43× | 7.38× | 32/32 |
| `nine256` | 1,075.3 | 298.0 | 3.59× | 3.59× | 4.51× | 4.47× | 32/32 |
| `negative256` | 306.0 | 212.6 | 1.43× | 1.44× | 6.72× | 6.75× | 32/32 |
| `blend256` | 463.1 | 370.2 | 1.26× | 1.25× | 2.37× | 2.35× | 0/32 |
| `readnegative1` | 77.4 | 76.1 | 1.03× | 1.01× | 0.31× | 0.31× | 0/32 |
| `readnegative16` | 217.0 | 204.8 | 1.05× | 1.04× | 0.70× | 0.71× | 0/32 |
| `readparse256` | 229.5 | 225.1 | 1.02× | 1.01× | 3.04× | 2.98× | 15/32 |
| `readones256` | 208.6 | 209.0 | 1.01× | 1.01× | 2.98× | 3.03× | 17/32 |
| `readpairs256` | 277.4 | 271.5 | 1.00× | 1.01× | 2.62× | 2.63× | 0/32 |
| `readmixed256` | 612.3 | 578.5 | 1.06× | 1.05× | 1.31× | 1.30× | 0/32 |
| `readvaried256` | 1,067.2 | 991.5 | 1.08× | 1.08× | 0.90× | 0.89× | 0/32 |
| `readfive256` | 2,380.0 | 2,153.6 | 1.11× | 1.11× | 0.43× | 0.43× | 0/32 |
| `readsix256` | 2,596.3 | 2,552.5 | 1.01× | 1.00× | 0.42× | 0.42× | 0/32 |
| `readseven256` | 2,722.7 | 2,415.5 | 1.14× | 1.14× | 0.49× | 0.47× | 0/32 |
| `readeight256` | 1,978.3 | 2,001.6 | 0.99× | 1.00× | 0.61× | 0.62× | 0/32 |
| `readnine256` | 3,024.2 | 2,220.3 | 1.37× | 1.38× | 0.62× | 0.62× | 0/32 |
| `readnegative256` | 1,466.7 | 1,365.7 | 1.07× | 1.08× | 1.07× | 1.05× | 0/32 |
| `readblend256` | 1,202.6 | 1,101.1 | 1.10× | 1.08× | 0.82× | 0.81× | 0/32 |

In the [selected profile](profiles/runs.svg) for `readblend256`, the validator’s
instruction count fell from 6,075 to 2,618.
The full read fell from 20,572 to 17,105, about 17%. The bulk decoder
still accounted for 12,674, about 74% of the total. Every measured
pbrs case used fewer simulated instructions, with the same allocation
count and requested bytes. See [raw measurement windows](samples/runs-main.csv.gz)
for the inputs to the report.

The small changes for one ID and eight-byte reads are inconclusive.
The paired medians on the weakest control in each capture were 0.9935×
for eight-byte reads and 0.9925× for one-ID parsing. Both were within
1% of the previous version. Neither selected run recorded cgroup
throttling.

## Why these cases?

The [previous full-read trial](../packed-decode-20261211/README.md)
left a gap on mixed short and negative IDs. The [baseline profile](profiles/base.svg)
showed 6,075 of 20,572 simulated instructions per operation in
`validate_bulk_16`. Most of the remaining work was materializing the
field. The hypothesis for PK-04c was that a validator which skips the
whole proven prefix would reduce A3/A5 parse and read cost without
moving validation into the getter. We kept the existing scalar tail
and left the value decoder unchanged.

### Trials

All six patches apply independently to `3680a6b7330230ccc14e53e952807e24c1e6eba6`.
The CPU figures here compare the generated pbrs consumer with that
same consumer built from the base.

| Patch | What it tests | Outcome |
| --- | --- | --- |
| [prefix](prefix.patch) | Stop at the last terminator in the first nine bytes | Parsing 256 five-byte IDs took 1,225 ns versus 762 ns and lost 16/16 pairs, despite halving the instruction count. |
| [split](split.patch) | Check the one run that crosses the middle, then advance to the last complete value | Parsing mixed IDs improved 1.20×. Nine-byte IDs took 1,230 ns versus 1,084 ns and lost 16/16. |
| [bounded](bounded.patch) | Compute the final possible window start once and handle nine-byte values directly | The eight-byte parse needed 15% more instructions. The capture also recorded cgroup throttling, so exclude its times from decisions. |
| [slices](slices.patch) | Advance the remaining slice from one value boundary to the next | All 28 instruction counts fell, but in the longer run parsing negative IDs cost 342 ns versus 302 ns. Full reads of those IDs lost all 16 pairs. |
| [batch](batch.patch) | Look ahead for two complete ten-byte values | Parsing 256 negative IDs lost all 32 pairs. The longer CPU median rose from 301 to 464 ns despite fewer instructions. |
| [runs](runs.patch) | Check a sequence of ten-byte groups ending in 0 or 1 | Selected. Negative-ID parsing improved 1.44× and nine-byte parsing improved 3.59× in the longer run. |

## Reproduce the comparison

To rebuild on Linux, use a checkout with the base commit available,
Rust 1.100.0, protoc 35.1, Python 3.10+, GNU patch and Valgrind 3.24.0
with Callgrind. Use a new output directory. A populated Cargo cache
lets you set `CARGO_NET_OFFLINE=true`.

```sh
bash docs/evidence/packed-boundaries-20261211/replay.sh runs /tmp/pbrs-boundaries
```

- The [proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
  links both generated implementations, pbrs and Prost 0.14.4, into
  each release binary with thin LTO and one codegen unit. The script
  verifies the consumer source hash. Both consumers start from the same
  bytes and check decoded values and serialized bytes before warmup.
- [New inputs](inputs.patch) force the highest seven-bit group to be
  nonzero and clear all higher bits for each of five to nine bytes.
  Other cases use the [same distributions](../packed-decode-20261211/README.md)
  as the previous study. All IDs are `int64`. `blend` interleaves
  one negative value with three IDs in 0–255. `parse` means sequential
  IDs starting at zero. `read` adds a wrapping sum over the whole field.
- Linux 6.18.64 on AMD EPYC 9V74, logical CPU 4. Each process warms
  up for 2,048 operations. Sixteen blocks shuffle cases deterministically
  and reverse build and peer order every other block. Longer runs use
  four times the iterations. [Run metadata](samples/runs.json) records
  binary hashes and cgroup CPU accounting.
- Callgrind counts simulated instructions in the timed binary. The
  difference between 1,000 and 500 operations divided by 500 removes
  fixed window cost. A separate allocation-counting build measures
  requested bytes and allocation calls in two 2,000-operation windows.
  Counts can reflect compiler allocation elision. Ignore the incidental
  single timing samples in the [before](profiles/base.json) and
  [after](profiles/runs.json) call trees.
- The [comparison](measure_reads.py) reports process CPU and elapsed
  time separately, shows the same-binary Prost comparison, and then
  uses the faster Prost time from each pair to check sensitivity to
  binary layout. A time ratio above 1× favors the candidate. Each case
  stands on its own. These single-host measurements do not establish
  hardware counter results, RPC performance or production readiness.

## The safety argument

The [validator and direct paths](../../unsafe-invariants.md#112-classification-soundness-safe-code-shared-by-all-targets)
use a 16-bit mask. Each set bit means that byte continues the value.

- In a 16-byte window, a run of nine continuation bits has to include
  positions 7 and 8, counting from zero. There can be at most one value
  whose tenth byte falls inside the window. Check its range before
  skipping to the last terminator. A run starting at offset 7 needs
  byte 16, so keep that whole value for the next window or scalar tail.
- Once a ten-byte value has completed, later groups of ten bytes are
  safe to skip whenever the last byte is 0 or 1. They either contain
  one legal ten-byte value or several shorter ones. A larger byte
  requires ordinary validation. For example, a nine-byte integer
  followed by 2 is valid. A ten-byte integer ending in 2 overflows.
- [Generated-message coverage](../../../tests/runtime.rs) moves a
  negative value across nine offsets after a full block. It exercises
  overflow and truncation, including invalid first and second values
  in a pair. The [mask sweep](../../../src/wire.rs) separately checks
  that each prefix the bulk loop consumes is complete and valid.
  The public error type reports parsing failure without identifying
  the kind of malformed input.

## Compatibility checks

The [runtime change](https://github.com/mingley/pure-protobuf/commit/cf21565589608cdfb452689b05555dbb885867bc)
includes the generated-message and prefix tests. Its production source
matches [the measured patch](runs.patch). The full-read campaign used
the same generated code, fixture bytes and allocation counter in every
trial. The tests below exercise the runtime itself.

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
```

Stable Rust 1.100.0 passed 270 library, runtime, shared and fuzz
regression tests. Rust 1.85 passed 231 library and runtime tests. The
differential campaign checked 17,843,009 inputs with no divergence.
The embedded target was compile-only. The generated shared consumer
passed 248 tests in 19 upstream suites and one local regression suite,
with five files and two scoped cases excluded.

The [conformance report](conformance.json) covers the native pbrs
debug binary at `cf21565` using the cached Google v35.1 runner
(SHA-256 `a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`).
Two required passes and one enforcing recommended behavior each passed
5,631 binary/JSON and 909 text cases through Edition 2023 with no skips.
The [release-mode conformance script](../../../scripts/conformance.sh)
builds a fresh runner. Arm execution, Miri, the original Google kernel
conformance program and release qualification are outside this check.

## When to revisit this change

Keep the malformed cases and signed-width controls. Investigate any
loss of scalar agreement, compatibility failure or repeatable
regression above 1% on a primary case. Follow the [development
measurement rules](../../plan/world-class/README.md#worker-protocol).
Instruction counts, CPU time and the fraction of pairs above target
answer different questions. No production ranking follows from a
single CPU.

The next experiment is to profile and reduce materialization cost on
five-, six- and seven-byte values. They still use the slow scalar decoder
after validation. Keep caller-provided storage, malformed prefixes,
overlong zeros, the nine-byte tail and cached reads in the comparison.
Repeat the small-message controls after any code layout change.
