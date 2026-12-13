# Writing packed fixed-width values with DynamicMessage

**PK-18d · December 13, 2026 · local dev-loop.** For application code,
[choose the right Value](../../guides/codegen.md#which-value-should-i-push)
and [reuse an output buffer](../../guides/codegen.md#read-and-append-a-repeated-extension).
For another measurement, [run the replay](#reproduce-the-comparison).

The [prior experiment](../reflection-packed-20261213/README.md) found four
CPU losses to `prost-reflect`. Each involved 256 `fixed32` or `double` values.
The [writer](../../../src/dynamic.rs) now selects the length
calculation and matching encoder together before looping over the values.
Both ignore values of the wrong type. Empty messages can skip the field
walk, and a message with only unknown fields still writes those records.

## How close is 3×?

On two clean builds with two captures each, the new writer used less
median paired CPU time than `prost-reflect` in all 28 original cases.
**14 of 28** reached 3× on CPU, elapsed time, p50 and p99 together in all
four captures. For the 18 single-field packed cases, **6 of 18** did.
Counting only CPU gives the same totals. None of the four original losses
reached 3×. The eight [extra size controls](#what-happens-with-fewer-values)
below test how this changes with shorter inputs.

Here are the four targets in ns per write. B is the [previous pbrs](https://github.com/mingley/pure-protobuf/commit/ed00088f0e0c21af21719647c9b20dbbab835ae5),
T is [this change](https://github.com/mingley/pure-protobuf/commit/0af591cbf0c2678ea7d1c0de6715095bccc5965c)
and P is `prost-reflect` 0.16.5. Times show medians from the first capture.
Ratios show the median paired CPU ratio in each capture. Above 1 favors T.

| Values and output | CPU B / T / P | p50 T / P | p99 T / P | B / T | P / T |
| --- | ---: | ---: | ---: | ---: | ---: |
| fixed32, fresh | 493 / 300 / 427 | 311 / 451 | 336 / 481 | 1.62 / 1.63 | 1.43 / 1.41 |
| fixed32, reuse | 726 / 368 / 412 | 376 / 420 | 476 / 601 | 1.95 / 2.00 | 1.12 / 1.15 |
| double, fresh | 532 / 320 / 507 | 331 / 496 | 371 / 566 | 1.67 / 1.64 | 1.58 / 1.54 |
| double, reuse | 850 / 387 / 449 | 380 / 426 | 401 / 616 | 2.15 / 2.21 | 1.19 / 1.18 |

**Costs and controls.** The four targets used 42.2–49.4% fewer instructions.
Fresh fixed32 and double outputs still needed one allocation for 1,027 and
2,051 bytes respectively. Both reused the caller's buffer without allocating.
Across the original 28, no instruction count increased. Requests and
requested bytes were unchanged. The probe's executable text grew by
9,780 bytes (0.55%, GNU `size`).

The [independent rebuild](alternate-runs.json) and [repeat](alternate-repeat.json)
reproduced all three cost files and all four profiles byte for byte.
Reused scalar output took more CPU in each capture (B / T from 0.966 to
0.997). One reused ID dropped to 0.947 in one capture. CPU direction for
these small lists and several fresh fields varied. Expanded reuse had a
worse p99 in the first capture (1,572 → 2,133 ns) and improved on repeat
(1,538 → 1,488 ns). Keep these controls when testing other machines.

## What happens with fewer values?

[The size check](sizes.py) keeps the same two binaries, replaces only the
`words` and `double` inputs with C++ `protoc` output and retains the same
case order. [Eight extra controls](sizes.json) cover one value and a
128-byte payload, where the length grows to two bytes. They have their
own two captures and are separate from the 28 above.

The [first trial](https://github.com/mingley/pure-protobuf/commit/efff1dbae7db77a0d990b7c23148d31630cf0958)
selected the field type twice in the write path. One-element lists used
[9–16 extra instructions](first-trial.json) per write. Selecting the writer while calculating
the length and skipping empty unknown-field sizing brought all eight
controls within the 1% instruction limit. Allocation counts and requested
bytes were unchanged. Only a single fresh double took more paired CPU time
in both captures (B / T of 0.987 and 0.981).

| Payload | Change in instructions B to T | CPU P / T | p99 P / T |
| --- | ---: | ---: | ---: |
| 1 fixed32, fresh | −1.07% | 5.57 / 5.55 | 3.65 / 3.92 |
| 1 fixed32, reuse | +0.25% | 6.48 / 6.15 | 4.52 / 4.41 |
| 1 double, fresh | −1.04% | 5.62 / 5.68 | 3.27 / 3.74 |
| 1 double, reuse | +0.70% | 6.72 / 6.46 | 5.26 / 4.77 |
| 32 fixed32, fresh | −32.96% | 3.11 / 3.17 | 2.64 / 2.68 |
| 32 fixed32, reuse | −40.51% | 3.03 / 2.96 | 2.78 / 2.79 |
| 16 doubles, fresh | −25.40% | 3.89 / 4.26 | 3.31 / 3.26 |
| 16 doubles, reuse | −32.78% | 4.08 / 4.23 | 3.44 / 3.61 |

All four single-value cases reached 3× on the four metrics together.
At 128 bytes only fresh doubles did. For reused doubles p50 was 2.83×
in each capture. Both `fixed32` cases missed on p50 and p99.

## Where the work went

The [fixed32 baseline](base-words.svg) and [double baseline](base-double.svg)
each show two packed length scans under `encode`. One belongs to the
whole-message size check and the other prepares the packed header. Each
cost 920,064 instructions over 256 writes, together about 54% of the batch.

| Reused output | Total instructions | Of which whole-message size check | Rest of batch |
| --- | ---: | ---: | ---: |
| fixed32 before | 3,437,067 | 956,672 | 2,480,395 |
| [fixed32 after](trial-words.svg) | 1,738,507 | 368,384 | 1,370,123 |
| double before | 3,441,931 | 958,976 | 2,482,955 |
| [double after](trial-double.svg) | 1,743,371 | 370,688 | 1,372,683 |

The selected `packed_payload` writer uses 987,136 instructions in each
batch, about 57% of the total. Emission was inlined before. Length scans
are inlined now. The remainder includes the header scan, emission, buffer
handling and probe overhead. The profiles cannot separate every inlined
operation. This measures writes of parsed messages. Standalone
`serialized_len`, parsing, generated bindings and gRPC need separate tests.

## Reproduce the comparison

Run from the repository root. The first two commands validate the
archived results offline. The rebuild needs both Git commits, a populated Cargo
cache or registry access, Rust 1.100.0, Python 3.12, `protoc` 35.1, GNU sed
and Valgrind 3.24.0. Choose an available core. CPU 2 on this shared
x86-64 Linux host was pinned by affinity but could still run other work.

```sh
study=docs/evidence/reflection-fixed-20261213
bash "$study/replay.sh"
python3 -B "$study/sizes.py"
out="$(mktemp -d)/measure"
taskset -c 2 bash "$study/replay.sh" "$out"
taskset -c 2 python3 -B "$study/sizes.py" "$out"
```

[The replay](replay.sh) reuses the [locked consumer and measurement protocol](../reflection-packed-20261213/README.md#reproduce-the-measurements)
with `reflect`, Prost 0.14.4 and `prost-reflect` 0.16.5. It checks exact
canonical bytes from C++ `protoc`, then compares `serialize` with
`encode_to_vec` and `encode` with `encode` on cleared, equally sized
vectors. Both implementations start with a parsed dynamic message.
Descriptor loading, parsing and setup stay outside the measurement.

- [First capture](runs.json) and [repeat](repeat.json) use the same release
  binaries. Each runs all six process orders with P in the baseline binary.
  The [probe](../reflection-packed-20261213/probe.rs) records wire bytes,
  iterations, batch CPU and elapsed ns, then p50 and p99 ns from 4,096
  individually timed writes. Timer overhead matters for short writes.
- [Baseline](base.json), [trial](trial.json) and [peer](peer.json) record
  wire bytes, Callgrind instructions per 256 writes, requests per write
  and requested bytes per write. Allocation counting uses a separate
  64-write batch. Reallocations count as requests.
- [The check](check.py) requires at least 2% fewer instructions on each
  target, at most 1% more on any of the 28 cases and no allocation increase.
  Revisit the change if a repeatable comparison fails those bounds or if
  lengths and bytes diverge on any sink. The separate size check fails
  on an instruction increase over 1% or any allocation increase in its
  eight controls. Use a fresh output directory for each build.

**Next experiment.** Compare a contiguous vector and a segmented sink at
1, 16, 32 and 256 values. Count `put_slice` calls and copied bytes, then
measure whether grouping small writes repays its copying cost on each sink.
Keep exact bytes, mixed variants, both scalar controls and the size check
before writing into a caller's buffer.

## Compatibility and guide checks

The [segmented sink test](../../../tests/dynamic.rs) covers all six
fixed-width kinds, mixed `Value` variants, unknown-only messages, signed
zero, NaN bits and multi-byte tags. It compares an independently
assembled wire with `serialized_len`, `serialize` and `encode` at lengths
around both transitions to a two-byte payload length.

On [0af591c](conformance.json), Google's v35.1 runner passed twice in required
mode and once in recommended mode through Edition 2023. Every run recorded
5,631 binary/JSON and 909 text successes with no skips. The Edition 2024
extension example below is a separate fixture check.

```sh
cargo test --locked -p pbrs --lib --test dynamic --test wire_out_dyn --test dynamic_required_merge \
    --test depth --test conformance_json_output --test differential_binary
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo clippy --locked -p pbrs --no-default-features --features reflect --lib --test dynamic -- -D warnings
for version in +1.85.0 +1.100.0; do
    cargo "$version" test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
    RUSTDOCFLAGS='-D warnings' cargo "$version" doc --locked -p pbrs --lib --no-deps --no-default-features --features reflect
done
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo deny --locked --offline --workspace check
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
cargo fmt --all -- --check
python3 -B scripts/plan-lint.py
```

Rust 1.100 passed 306 focused tests, strict Clippy, alloc-only Cortex-M
compilation and offline Cargo Deny. Each Rust toolchain passed 203
reflection-only tests and strict rustdoc. Both compiled the guide as a
separate consumer and matched Python upb on seven inputs and C++ `protoc`
on six. The seventh includes a same-number unknown field that the text
format cannot round-trip. Independent reader testing remains open.

To run the [guide comparison](../reflection-packed-20261213/README.md#check-the-repeated-extension)
against this source pin, install `protobuf==7.35.1` with the upb backend
for Python 3.12 and use `protoc` 35.1. From the repository root run

```sh
cd docs/evidence/reflection-packed-20261213
for toolchain in 1.100.0 1.85.0; do
    sed 's/^source = .*/source = "0af591cbf0c2678ea7d1c0de6715095bccc5965c"/' peers.py |
        RUSTUP_TOOLCHAIN="$toolchain" python3 -B -
done
```
