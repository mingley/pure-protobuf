# Writing packed fields into one buffer or two

**PK-18e · dev-loop · reflected messages.** If you already have a
`DynamicMessage`, use `encode` to write it into your buffer. You can keep
using the same [field values](../../guides/codegen.md#which-value-should-i-push).
In this test, writing 256 `fixed32` values took **467 ns of CPU instead
of 1,304 ns** when the field crossed a split in the output. The same
message took 261 ns instead of 317 ns on a single slice.

[The previous writer](https://github.com/mingley/pure-protobuf/commit/3464bb2b7a797b526e9598e5a769aca51a2ef556)
(B) sent each value separately. [The tested writer](https://github.com/mingley/pure-protobuf/commit/5a5ccbecf0d93ff9681fe27def02e65bdf547c62)
(T) groups eight matching fixed-width values in a 32- or 64-byte array.
If a group is short or contains a mismatch, it checks the remaining
values one at a time from the start of that group. The initial size check
still runs before any writes. P is `prost-reflect` 0.16.5.

## Where do we reach 3×?

For 256 values, the table gives ns per write, using the medians of the
first capture. The last column gives the median paired CPU ratio for
each of the two captures. Higher than one favors T.

| Field and destination | CPU B / T / P | p50 T / P | p99 T / P | CPU P / T |
| --- | ---: | ---: | ---: | ---: |
| fixed32, slice | 317 / 261 / 395 | 261 / 400 | 296 / 470 | 1.55 / 1.56 |
| fixed32, two slices | 1,304 / 467 / 1,359 | 470 / 1,282 | 526 / 1,367 | 2.85 / 2.89 |
| double, slice | 333 / 261 / 435 | 270 / 420 | 276 / 481 | 1.67 / 1.68 |
| double, two slices | 1,177 / 498 / 1,314 | 506 / 1,302 | 631 / 1,792 | 2.61 / 2.63 |

- **10 of 16 slice cases** reached 3× the peer on CPU, elapsed time, p50 and
  p99 together in both captures. All 16 used less CPU than P. The four
  rows above missed 3× on CPU. Both 32-value single slices missed on
  latency. A single `fixed32` on one slice took about 1.6% more CPU than B.
- **14 of 28 vector cases** reached 3× on all four measures, as did **6
  of 8** [shorter cases](vector/sizes.json). The four 256-value fixed-width
  vector cases reached 1.55–2.05× the peer on CPU. For those four, T used
  35–43% fewer instructions than B. Fresh outputs allocated once
  and reused outputs did not allocate.

## Why the destination matters

For 256 values the number of `put_slice` calls including headers fell
from 258 to 34. Exactly 1,027 or 2,051 bytes reached the sink. The split
adds one sink copy. All three implementations allocated zero times
inside the slice measurements. Allocation counts and requested bytes
were unchanged across all 52 comparisons.

For 256 writes of the long `fixed32` case, the packed writer accounted
for 4,542,208 of 5,321,739 instructions [across two slices](sinks/base-chain.svg)
and 757,760 of 1,511,947 [on one](sinks/base-slice.svg). With grouping
that fell to [780,800 of 1,561,099](sinks/trial-chain.svg) and
[350,720 of 1,105,675](sinks/trial-slice.svg). The size check now costs
368,640 instructions on either path. GNU `size` reports 8,824 more text
bytes in the slice executable and 5,632 more in the vector executable.

## What got slower?

The instruction check passed, with no increase above 0.27%. Some
controls took more CPU. For instance, in the second capture B / T was
0.875 on reuse with several fields and 0.851 on reuse with a nested
message. We [rechecked six cases](controls.py) in 24 adjacent pairs,
alternating B first and T first. Each process still ran the full vector
workload. These are median paired CPU ratios against the previous writer.

| Input | [Release with debug info](vector/controls.json) | [Release without it](release/controls.json) |
| --- | ---: | ---: |
| Expanded field, fresh | 0.958 | 1.113 |
| Two scalar fields, reuse | 0.997 | 1.015 |
| Several fields, reuse | 0.967 | 0.988 |
| Nested message, reuse | 0.958 | 1.003 |
| 256 fixed32, reuse | 1.351 | 1.300 |
| 256 doubles, reuse | 1.364 | 1.334 |

Only the several-field control took more CPU in both paired checks.
It contains two `fixed32` values and one `double`, too few to group.
It used 0.89% fewer instructions and zero allocations in both writers
in the profiled build. The [second build](release-controls.sh) changed
debug information and ran separately on the same shared CPU. This
experiment cannot isolate code layout or scheduling effects.

**Next comparison.** Profile short heterogeneous messages and lengths
7, 8, 9, 15, 16 and 17 before changing the writer again. Separate the
initial size check from computing the packed prefix and emitting values.
Multiplying list length by width would overcount mismatched values.
Preserve the preflight check, both scalar controls and every split point.

## Reproduce the comparison

From a checkout with both commits, the first command validates the saved
results offline. The other commands compile and measure in a new directory
and check the same inputs against Python upb.

```sh
study=docs/evidence/reflection-sinks
bash "$study/replay.sh"
out="$(mktemp -d)/measure"
taskset -c 2 bash "$study/replay.sh" "$out"
taskset -c 2 bash "$study/release-controls.sh" "$out"
python3 -B "$study/upb.py" "$out/sinks"
```

The run used x86-64 Linux, Rust 1.100.0 release builds with debug info
level 1, GNU sed, Python 3.12, C++ `protoc` 35.1 and Valgrind 3.24.0.
Use an available CPU on your host. Affinity limits migration but leaves
the CPU available to other processes. The last command alone requires
`protobuf==7.35.1` with the upb backend.

### Inputs and outputs

[The consumer](sinks.rs) checks each implementation against
[canonical inputs](cases.py) from the same [schema](../reflection-packed-20261213/cases.proto).
Each message has one repeated field. The `fixed32` values start at zero
and increase by one. Doubles cycle through 1.5, −0.0, −0.25 and 0.125.
We checked all eight wires independently with [Python upb](upb.py).

Both public `encode` methods write an already parsed message to a buffer
of exactly the canonical wire length. The slice starts with every expected
bit inverted. Each iteration creates a new cursor over the same storage.
The two-slice version splits halfway through the element at index
`n / 2`, then joins the slices with `BufMut::chain_mut`. The benchmark
checks the final output bytes and remaining capacity for each case.
The [regression test](../../../tests/dynamic.rs) also tries every split
point on all six fixed-width types, including mismatched values, signed
zero and NaN payloads. It keeps the unknown-field tests from PK-18d.

This synthetic split exercises a noncontiguous destination. The
[gRPC output implementation](../../../pbrs-grpc/src/wire/encode.rs)
collects small writes into a `BytesMut`. Transport performance needs
separate client and server measurements.

### What the counters measure

- [The replay](replay.sh) uses the [locked consumer](../reflection-person-20261207/consumer.lock)
  with the `pbrs` feature `reflect`, Prost 0.14.4, `prost-reflect` 0.16.5
  and `bytes` 1.12.1. The [first capture](sinks/runs.json) and [repeat](sinks/repeat.json) each
  run all six process orders. The peer uses the baseline binary.
  Each row holds wire length, iterations, batch CPU and elapsed ns,
  then p50 and p99 ns for 4,096 individually timed writes. Both captures
  use the same binaries. Timer overhead matters for short writes.
- [Before](sinks/base.json), [after](sinks/trial.json) and [peer](sinks/peer.json)
  cost rows hold wire bytes, Callgrind instructions for 256 writes, then
  allocation requests and requested bytes per write. The separate
  [meter](../reflection-person-20261207/pool-reuse/meter.rs) runs 64 writes.
  The [vector controls](vector/runs.json), [repeat](vector/repeat.json)
  and [shorter inputs](vector/sizes.json) follow the [prior protocol](../reflection-fixed-20261213/README.md#reproduce-the-comparison).
- [The trace](trace.py) instruments a private copy of `bytes` for one
  untimed write per case. It verifies the lockfile change is limited to
  that local path. [Base](sinks/base-writes.json), [trial](sinks/trial-writes.json)
  and [peer](sinks/peer-writes.json) rows count `put_u8`, `put_slice`,
  sink copies, bytes copied into the sink and bytes grouped into local
  arrays. `put_u8` delegates to `put_slice` and is already included in
  that count. A write crossing the split performs two sink copies. The
  last counter records source-level grouping. The optimizer may keep
  temporary data in registers or eliminate stores.
- [The report](report.py) rejects an instruction increase above 1% or
  an allocation increase on any of the 52 cases. The targeted 16-, 32-
  and 256-value sink cases and the four long vector cases must save at
  least 2% in instructions. Revisit the change on a reproducible failure
  or any difference in output, including on an arbitrary `WireOut` sink.

## Compatibility checks

[Google protobuf v35.1](conformance.json) ran the required suite twice
and the recommended suite once on `5a5ccbe`. Each passed 5,631 binary/JSON
and 909 text cases through Edition 2023 with zero skips. Both toolchains
also matched the [Edition 2024 guide example](../reflection-packed-20261213/README.md#check-the-repeated-extension)
on seven Python upb inputs and six C++ text round trips. That fixture
does not establish general Edition 2024 conformance.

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

To run the extension guide on the same revision with the upb environment
above, run from the repository root

```sh
cd docs/evidence/reflection-packed-20261213
for toolchain in 1.100.0 1.85.0; do
    sed 's/^source = .*/source = "5a5ccbecf0d93ff9681fe27def02e65bdf547c62"/' peers.py |
        RUSTUP_TOOLCHAIN="$toolchain" python3 -B -
done
```
