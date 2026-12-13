# Where packed reads allocate

**PK-04v · dev-loop.** Keep the current decoder. Both changes that
avoided an empty field's copy [slowed other reads](#decision-and-next-experiment).

On a message with 16 IDs in eight packed fields,
all five allocation requests happen during parsing. The first getter
makes none. In a single field the getter accounts for three of five.
Timing only the getter would miss most of the cost of the split message.

To see the allocation requests for each field, run this from the repository
root with Python 3.10 or later. It reads the archived results without
building Rust.

```sh
python3 -B docs/evidence/packed-empty-20261213/compare.py --paths
```

## Follow the first two fields

The [earlier trace](../packed-suffix-20261213/README.md) showed that
16 IDs split into eight fields never reached bulk decoding. The new
[probe](empty.rs) measures a generated `Ids::parse` and its first full
read. It then feeds the same byte ranges to `PackedI64::append_varint_run`
one at a time. The step totals must equal the generated parse. The
[replay](compare.py) also checks them against a separate batch of 2,000
parses and reads for each pbrs build.

| Layout of 16 IDs | First field | Second field | Later fields | First getter | Total |
| --- | --- | --- | --- | --- | --- |
| One | 184 | — | — | 224 | 408 |
| Two | 184 | 224 | — | 0 | 408 |
| Eight | 200 | 32 | 64 on field 3, 128 on field 5 | 0 | 424 |

Numbers are requested bytes, including reallocations, on x86-64 at
[`936de74`](https://github.com/mingley/pure-protobuf/commit/936de747ad19002e9b88f36540d248af6208805f).
For eight fields the first two requests cover the 73-byte message in
a private [`Wire`](../../../src/lazy.rs) (96 bytes with reference counts
and alignment) and 104 bytes of [field storage](../../../src/packed.rs).
The second field forces the first two payloads into a vector. The vector
requests 32, 64 and 128 bytes as it grows. Prost 0.14.4 requests 224 bytes
in three calls for the complete read. Neither experiment changes those
five pbrs requests. See the [step counts](condition/paths.json) for
256 IDs and the single-field control.

## Empty fields

An empty packed field can legally precede a field containing values.
In `0a 00 08 01`, the first field has zero bytes and the next adds one
unpacked ID. On borrowed input the baseline copies the entire message
before seeing that the first field has no values. A single empty field
at the end already needs no copy.

* [Changing the slice condition](empty.patch) avoids the copy. However,
  with 256 unpacked IDs after an empty field, parsing slowed by 2–3%
  and reading by 4–7% in two captures. Three of the 47 ordinary cases
  also repeatedly crossed the 1% slowdown limit.
* [Checking just before creating a wire buffer](guarded.patch) leaves
  the existing slice path in place. It still calls the codec validator
  on an empty slice. It keeps the offset check for oversized inputs.

The table compares the second experiment with the baseline and with
the faster linked Prost. CPU ratios are medians of 16 paired blocks
on CPUs 4 and 2. Values above one favor the second experiment.
Allocation probes run in separate executables.

| Parse input | Requests before → after | Bytes before → after | Baseline / guard | Prost / guard |
| --- | ---: | ---: | ---: | ---: |
| One empty field | 0 → 0 | 0 → 0 | 1.010 / 1.005 | 1.37 / 1.34 |
| Two empty fields | 1 → 0 | 24 → 0 | 2.454 / 2.479 | 1.06 / 1.04 |
| 16 empty fields | 1 → 0 | 48 → 0 | 2.125 / 2.091 | 1.27 / 1.26 |
| Empty then 16 unpacked ones | 5 → 4 | 456 → 400 | 1.156 / 1.184 | 0.95 / 0.96 |
| Empty then 256 unpacked ones | 5 → 4 | 4,776 → 4,240 | 1.040 / 1.048 | 1.42 / 1.44 |

For two empty fields Callgrind measured [519](condition/profiles/parseempty/base-1000.svg)
simulated instructions per parse on the baseline and
[235](guarded/profiles/parseempty/trial-1000.svg) under the guard.
The counts subtract the 500-read window from the 1,000-read window
and divide by 500. For an empty field and 256 unpacked ones the
[baseline](condition/profiles/parseexpanded/base-1000.svg) and
[guard](guarded/profiles/parseexpanded/trial-1000.svg) took 16,751
and 16,443 instructions. The largest saving there was the avoided
536-byte allocation.

The latency probe times 16,384 individual reads per build, CPU and
input, including clock overhead. For an empty field followed by 256
unpacked ones, p50 / p99 in nanoseconds varied across CPUs.

| CPU | Baseline | Guard | Prost in baseline | Prost in guard build |
| --- | ---: | ---: | ---: | ---: |
| 4 | 872 / 1,593 | 871 / 912 | 1,231 / 1,292 | 1,231 / 2,314 |
| 2 | 881 / 941 | 871 / 1,022 | 1,172 / 1,332 | 1,172 / 1,262 |

The clock measured 20 / 31 ns. The p99 change reversed on the second
CPU. A general tail-latency improvement remains unproven.

## Decision and next experiment

**Keep the current runtime.** The guard had no repeated slowdown above
1% in the 18 empty-field cases. In the separate 47-case comparison,
`readsplit256` slowed 1.9% and 1.6% and `parse256` slowed 3.4% and
3.1% on CPU. Both missed the [local gate](../../plan/world-class/README.md).
Treat attribution cautiously. The linked copies of unchanged Prost
differed by more than 2% on at least one clock in 12 and 8 of 47 cases.
`parse256` still took 800 simulated instructions in both pbrs builds.

All three builds reached median 3× Prost on both clocks and both CPUs
in **6 of 47** ordinary cases. They fell below parity on at least one
clock in both captures in **27 of 47**. Of 18 cases with empty fields,
only the two parse-only cases with 256 mixed IDs and one empty field
met 3×. Reading the values removed that advantage.

Next, isolate the first 96-byte allocation with a shared-buffer control
for one, two and eight fields. Include a `Bytes` clone in each operation
for both `parse_bytes` and Prost `decode`, then read every ID. Track a
slice starting from the same bytes separately. Check retention of a
large enclosing message before changing how the first field is stored.
Keep `parse256` and `readsplit256` as early controls.

## Reproduce

```sh
bash docs/evidence/packed-empty-20261213/replay.sh
cargo test --locked -p pbrs --test repeated_storage
python3 -B docs/evidence/packed-empty-20261213/peers.py
```

The [tests](../../../tests/repeated_storage.rs) count allocation requests
through the first complete read of eight packed pairs. They also check
empty fields on shared input, a later value of seven and truncation.
The shared-input test clones `Bytes` **before** counting. Creating the
first shared handle can allocate. The test allows one request for the
generated message's cold fields. The comparison with Prost above uses
borrowed slices for both peers.
The [peer check](peers.py) uses the same field 76 bytes with protoc
35.1 and Python `protobuf==7.35.1` with upb. Both accepted three valid
inputs, agreed on canonical bytes and rejected the malformed value.

To test the proposed optimization, use a scratch checkout at `936de74`.
Apply [the failing tests](regression.patch) there. They expose a retained
parent and an extra request on borrowed input. Apply either runtime
patch separately to the same base and run
`cargo test --locked -p pbrs --lib --test runtime --test repeated_storage`.
Both scratch builds passed all 299 tests and focused Clippy. Neither
went through full Google conformance or release qualification.

To rebuild, keep the baseline commit locally and choose a second CPU
other than the highest allowed CPU. The [builder](build.sh) extracts
the pinned source, checks the [consumer hashes](sources.sha256)
and uses release mode with thin LTO and one codegen
unit. We used shared Linux on AMD EPYC 9V74, Rust 1.100.0, protoc 35.1,
GNU patch and Valgrind 3.24.0.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-empty-20261213/replay.sh "$work/run"
```

Each peer parses a fresh owned message from the same borrowed slice.
`parse` drops it immediately, `read` also sums all IDs, and the
[segment suite](../packed-segments-20261212/segments.rs) includes edits.
The driver checks the sequence, re-encoding, edits and an invalid
payload before timing. Read `empty16` as 16 empty fields. In the other
layouts the suffix counts IDs. `leading` and `trailing` place a single
empty field around one packed run. `expanded` prefixes unpacked ones
with an empty field.

The [harness](../packed-construction-20261211/measure.py) alternates
peer and build order, quadruples iterations on CPU 2 and uses separate
allocation probes. [Scoring](../packed-nine-20261213/summary.py)
takes the faster Prost link per block for each clock. No batch capture
recorded CPU throttling. The measurements cover local generated bindings.
They cannot establish kernel, reflection or gRPC performance.
