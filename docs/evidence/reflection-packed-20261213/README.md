# Writing repeated fields with DynamicMessage

**PK-18c · December 13, 2026 · local dev-loop.** If you're editing an
extension, start with [the working example](../../guides/codegen.md#read-and-append-a-repeated-extension).
If you're comparing writers, run [the replay](#reproduce-the-measurements).

For 256 IDs from 0 through 255, writing into a reusable vector now makes
**zero allocation requests**, down from seven. Fresh output needs one
request for 387 bytes, down from nine requests totalling 1,411 bytes.

## How much faster is reflection?

Across both captures, pbrs used less median paired CPU time than
`prost-reflect` in **24 of 28** cases. Fourteen reached 3× on CPU and
twelve reached 3× on CPU, elapsed time, p50 and p99 together. The
single-field packed subset reached those two thresholds in 6/18 and
4/18 cases. These are local writes of already parsed dynamic messages.
Generated bindings, parsing, descriptor loading and gRPC have separate
[measurements and gaps](../../gap-audit.md).

The table shows selected first-capture medians in ns per write. The final
column shows the two paired peer CPU / pbrs CPU ratios. Above 1 favors
pbrs. **B** is [a94fb1b](https://github.com/mingley/pure-protobuf/commit/a94fb1bf44c022a900a7c6b9916bd5b4be425898),
**T** is [411e293](https://github.com/mingley/pure-protobuf/commit/411e2936eabade84ce85106332051341cee42f2c)
and **P** is `prost-reflect` 0.16.5.

| Case | CPU B / T / P | p50 T / P | p99 T / P | Peer / trial CPU |
| --- | ---: | ---: | ---: | ---: |
| 16 IDs, fresh | 169 / 54 / 212 | 70 / 221 | 90 / 260 | 3.86× / 3.98× |
| 256 IDs, fresh | 1,910 / 617 / 1,276 | 611 / 1,226 | 666 / 1,312 | 2.05× / 2.07× |
| 256 IDs, reuse | 2,497 / 874 / 1,241 | 856 / 1,217 | 921 / 1,272 | 1.44× / 1.45× |
| 256 negative ones, reuse | 1,964 / 1,678 / 5,881 | 1,572 / 5,383 | 1,588 / 8,753 | 3.47× / 3.60× |
| 256 fixed32, fresh | 903 / 506 / 439 | 521 / 436 | 651 / 486 | 0.86× / 0.91× |
| 256 fixed32, reuse | 1,658 / 730 / 423 | 721 / 421 | 736 / 466 | 0.57× / 0.57× |
| 256 doubles, fresh | 961 / 541 / 473 | 521 / 480 | 561 / 526 | 0.88× / 0.91× |
| 256 doubles, reuse | 1,779 / 878 / 437 | 811 / 436 | 827 / 481 | 0.50× / 0.53× |

Compared with the earlier pbrs writer, the 18 packed cases used 10.7–53.7%
fewer instructions. Each nonempty single packed field made one allocation
request with fresh output and zero on reuse. Multiple fields and nested
messages can still allocate. Neither empty control had a consistent CPU
direction across captures. Empty reuse measured 0.97× then 1.03× versus
the previous writer. No case increased the instruction or request count.

A fresh rebuild reproduced all three instruction and allocation files
byte for byte. It again reached 3× on CPU in 14/28 cases. The count
including elapsed time and both percentiles rose from 12 to 13 because
`short/fresh` crossed the threshold. Only 12 did so in both builds.
Empty fresh output took 2–4% more CPU in the rebuild. Its instruction
and allocation counts were unchanged. Keep that control in the next run.

**Next experiment.** Both fixed-width types lost in both output modes.
For reuse, `encode` first checks the total size. It counts matching
elements again before writing each packed header. Profile those two scans
and emission separately. Recheck mismatched values before trusting
`items.len() * width`. Compare other sinks and message sizes too.

## What changed

A reflected packed field used to accumulate its bytes in a temporary
vector, then copy them to the output. Even a caller with an exactly sized
buffer paid for that vector. [The writer](../../../src/dynamic.rs) now
computes the packed length, reserves space when it owns the vector and
streams the header and values to the sink. Arbitrary `WireOut` implementations
keep their existing interface. They can see more, smaller writes.

Length and emission must agree before using that length in a header.
On `a94fb1b` this public sequence returned `6` for `serialized_len()`
and wrote zero bytes.

1. Create a dynamic message with a packed `fixed32` field at number 1.
2. Call `push(1, Value::Bool(false))`. This method accepts any `Value`.
3. Compare `serialized_len()` with `serialize()?.len()`.

The writer ignores the mismatched element. The size calculation now
does the same for all six fixed-width types. The [regressions](../../../tests/dynamic.rs)
cover an exact-sized sink, mixed types, all eight packed varint types at
127 and 128 payload bytes, appending to nonempty output, unrelated wire
records and values inserted without a field descriptor.

The first version at `63f0a09` cut instructions but slowed fresh writes
of 256 expanded IDs. The median paired CPU ratios were 0.946× and 0.918×
across two captures. `411e293` moves the expanded loop inside the scalar
writer. Singular fields use a one-element slice. When the descriptor is
missing, sizing and writing borrow each value directly. Synthetic fields
have explicit presence, so zero values still appear on the wire.

## Check the repeated extension

The [guide](../../guides/codegen.md#read-and-append-a-repeated-extension)
uses [Google's Edition 2024 fixture](../../../vendor/google/rust/test/extensions.proto).
With `protoc` 35.1, Python 3.12 and `protobuf==7.35.1` using upb, run
from the repository root with a populated Cargo cache.

```sh
export CARGO_NET_OFFLINE=true
study=docs/evidence/reflection-packed-20261213
python3 -B "$study/peers.py"
RUSTUP_TOOLCHAIN=1.85.0 python3 -B "$study/peers.py"
```

The [peer check](peers.py) compiles the guide with a [standalone consumer](extension.rs).
Input at tag 801 includes an empty message, an empty run, adjacent packed
and expanded records, negative values, both `int32` bounds and explicit
zeros. Rust and Python upb compare the serialized bytes before editing,
after appending −7 and after clearing. C++ `protoc --decode` and `--encode`
check those six cases. A seventh adds a same-number fixed32. Protobuf
text cannot round-trip that unknown record, so only Rust and Python upb
check the retained bytes `8d3201020304` after clear.

This exercises `DynamicMessage`. The plugin at `a94fb1b` rejected
`typed_extension=third_party_protobuf_rust_test.repeated_i32_extension`.
The generator still supports [singular selections](../../edition-2024.md#53-generated-code-extension-status).
CG-14b remains open for generated repeated access.

## Reproduce the measurements

Run the first command to read both captures offline. The second rebuilds
the two source revisions in a new directory. The original machine used
x86-64 Linux, Rust 1.100.0, release mode with debug info level 1, Python
3.12, `protoc` 35.1, GNU sed and Valgrind 3.24.0. Pick an available CPU if 2 is
unavailable. CPU affinity does not isolate a core from other workloads.

```sh
study=docs/evidence/reflection-packed-20261213
bash "$study/replay.sh"
taskset -c 2 bash "$study/replay.sh" "$(mktemp -d)/measure"
```

- [The cases](cases.py) generate [one proto3 schema](cases.proto) and
  canonical bytes using C++ `protoc`. The [locked consumer](../reflection-person-20261207/consumer.lock)
  uses `pbrs` with just `reflect`, Prost 0.14.4 and `prost-reflect` 0.16.5.
  [The probe](probe.rs) checks both length and wire bytes before timing and
  the final reused buffer afterward. Both sides start with an already
  parsed message. Pool construction, parsing and validation are outside
  the timed region.
- Fresh output includes allocation and drop via `serialize` or
  `encode_to_vec`. Reuse clears the same vector with capacity equal to the
  canonical wire length, then calls `encode` on each side. Code running
  with a different sink, allocator or build can behave differently.
- [Each capture](study.py) uses all six orders of baseline, trial and
  peer in separate processes. The peer uses the baseline executable.
  Case order is fixed. Each row warms up 32 times. The process CPU and
  elapsed columns give median nanoseconds per write across six batches.
  The final two columns give medians of paired CPU ratios. The p50 and
  p99 columns are medians of six per-process percentiles from separate
  samples of 4,096 writes each, including timer overhead. Short operations
  approach clock resolution. [First capture](runs.json) · [Repeat](repeat.json)
- [Cost rows](costs.py) give wire bytes, total Callgrind instructions
  for 256 writes, allocation requests per write and requested bytes per
  write. The [meter](../reflection-person-20261207/pool-reuse/meter.rs)
  runs separately over 64 writes, counts reallocations as requests and
  checks that releases balance. [Baseline](base.json) · [Trial](trial.json)
  · [Peer](peer.json) · [Baseline ID stacks](base.svg) · [Trial ID stacks](trial.svg)

## Compatibility checks

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge \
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

[Official conformance on 411e293](conformance.json) passed through Edition
2023. Each of two required passes and one recommended pass recorded 5,631
binary/JSON and 909 text successes with no skips. The separate Edition
2024 fixture exchange covers the examples above. It does not establish
general Edition 2024 conformance.

Rust 1.100 passed the 302 focused tests, strict Clippy, the alloc-only
Cortex-M check and the offline Cargo Deny policy. Rust 1.85 and 1.100
each passed 202 reflection-only tests, strict reflection rustdoc and the
guide exchange. The guide has not been tested by independent readers.
