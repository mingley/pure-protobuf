# Which packed reads reach the bulk decoder?

**Keep the existing decoder.** Splitting the loop into a separate
function saved no allocations or simulated instructions on any of 18
generated reads. Only `readones256` reached median 3× Prost on CPU and
elapsed time in both captures. **13 of 18** fell below parity on at
least one clock in both. Those counts held for the current code and
both experiments. These are dev-loop results for owned Rust bindings.

Run this from the repository root with Python 3.10 or later. It checks
the saved samples and prints per-case results without a Rust build.

```sh
bash docs/evidence/packed-suffix-20261213/replay.sh
```

## Find a control that skips the changed code

The [generated consumer](../packed-segments-20261212/segments.rs)
splits the same IDs into equal packed fields. [Both entry points](../../../src/packed.rs)
start bulk decoding at zero when a payload has at least 16 bytes.
For 16 IDs in eight fields, each pair has at most one ten-byte ID and
the other takes at most two bytes. Every field stays on the scalar path.

| IDs | Fields | Bulk calls per read | Extra instructions with caller addition | Extra instructions with direct return |
| ---: | ---: | ---: | ---: | ---: |
| 16 | 1 | 1 | 8 | 0 |
| 16 | 2 | 2 | 16 | 0 |
| 16 | 8 | 0 | 0 | 0 |
| 256 | 1 | 1 | 18 | 16 |
| 256 | 2 | 2 | 26 | 16 |
| 256 | 8 | 8 | 64 | 0 |

The [call counts](exposure.json) cover 1,000 reads in `packed_window`,
excluding warmup. [Replay](screen.py) checks them against the expected
paths in all three binaries, matches the executable hashes and compares
the instruction totals with the original timing binaries under Callgrind.
Instruction deltas use the 1,000 minus 500 iteration windows divided by 500.

**Next experiment.** Profile `parseeight16` and `readeight16` separately.
A full read took 4,118 simulated instructions and five allocation requests
for 424 bytes in pbrs against 2,440 and three for 224 bytes in Prost.
Trace the first retained field and the second field's merge through
`Packed::append_varint_run` and `Packed::append_bytes`. Separate storage
and vector growth from the final getter. Keep one and two fields as
controls and [check the 256-ID single field](../packed-varint-merge-20261212/README.md#next-experiment)
before changing how merges work.

## Why both experiments stopped

The [earlier prefix experiment](../packed-prefix-20261213/README.md)
helped a long run of nine-byte IDs but slowed other widths. We tested
whether the ordinary loop could start at zero on the remaining input
without adding overhead. Both variants keep the initial capacity check
in the caller. Neither looks for a run.

* [Caller addition](suffix.patch) adds the original offset to the
  helper's result. It slowed `readsplit256`, `readeight256` and
  `readeight16` by more than 1% in both captures.
* [Direct return](direct.patch) moves the addition inside the helper.
  In the x86-64 control binary the caller jumps to the helper.
  `readsingle256` still took 2.6% and 3.1% more CPU time.

The first version changed timings even on `readeight16`, which never
entered the helper. The two links of unchanged Prost differed by over
2% on at least one clock in 9 and 9 cases for caller addition, then 8
and 7 for direct return. These shifts limit attribution of small changes.
Neither version cleared the [2% improvement and 1% regression limits](../../plan/world-class/README.md).
We stopped before adding run detection or repeating the 47-case matrix.

| Generated read of 256 IDs | Current / caller addition | Current / direct return |
| --- | ---: | ---: |
| Six bytes | 1.014 / 1.006 | 0.986 / 1.002 |
| One to ten bytes | 1.016 / 1.014 | 0.986 / 1.010 |
| Nine then six | 1.002 / 0.994 | 0.991 / 0.988 |
| Six then nine | 1.012 / 1.006 | 1.026 / 1.001 |
| Nine bytes | 1.002 / 1.000 | 0.996 / 1.001 |

Each pair shows median process CPU ratios on CPUs 4 and 2. Values over
one favor the experiment. The [control profiles](controls/base-1000.svg)
for nine-byte IDs went from 37,881 simulated instructions to
[37,899](controls/trial-1000.svg) and [37,897](direct/controls/trial-1000.svg).
Validation stayed at 1,340 and the wide pair helper at 18,870.
These profiles use the controls executable. The table uses the separate
[width-order consumer](../packed-prefix-20261213/switch.rs).

For example, p50 / p99 elapsed nanoseconds for nine-byte IDs in the
direct-return comparison were as follows. Replay includes both links
of Prost and all six width patterns. Each distribution contains 16,384
individually timed reads, including clock overhead. The clock control
measured 20 / 31 ns in both captures.

| CPU | Current | Direct return | Prost in current build | Prost in direct build |
| --- | ---: | ---: | ---: | ---: |
| 4 | 1,953 / 3,505 | 1,963 / 3,525 | 1,342 / 2,624 | 1,322 / 2,604 |
| 2 | 1,953 / 3,585 | 1,973 / 3,635 | 1,342 / 2,704 | 1,322 / 2,664 |

## Reproduce the comparison

The baseline is [`cc3858b`](https://github.com/mingley/pure-protobuf/commit/cc3858be71d8af98245026924eeee5b222252453).
Each operation parses the same borrowed bytes into a fresh message,
sums all the IDs and drops the message. Both libraries check the input
before timing. The [paired harness](../packed-construction-20261211/measure.py)
alternates peer and build order over 16 blocks. [Scoring](../packed-nine-20261213/summary.py)
uses the faster linked Prost 0.14.4 per block on each clock. The second
capture uses four times as many batch iterations. Allocation probes run
in separate builds. No capture recorded cgroup CPU throttling.

For a fresh run keep the baseline commit locally. Use Linux, Python,
GNU patch, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.0. Our machine
was a shared AMD EPYC 9V74. Choose a second allowed CPU other than the
highest numbered one. The script builds in a new directory with thin
LTO and one codegen unit and verifies the [fixture hashes](sources.sha256).

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-suffix-20261213/replay.sh "$work/run"
```

## Check correctness

The unchanged source passed 297 tests. In a scratch checkout, add
[the offset test](offset-test.patch) to exercise 280 combinations of
starting position, payload length and final varint. It checks the existing
values, decoded prefix and scalar tail, including overflow and truncation.
Run the following from that checkout, first with the test alone, then
with `suffix.patch`, then with `direct.patch` layered on top. The peer
check requires Python `protobuf==7.35.1` with upb.

```sh
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
python3 -B docs/evidence/packed-prefix-20261213/peers.py
```

All three scratch builds passed 298 tests and Clippy. Generated `parse`
and `parse_bytes` agreed with the [protoc and Python upb cases](../packed-prefix-20261213/peers.py)
on six reads, six edits and six malformed messages. Full conformance,
direct upb C and C++ performance, reflection, other hosts and gRPC
measurements are outside this comparison.
