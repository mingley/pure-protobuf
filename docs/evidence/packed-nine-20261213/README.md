# How fast is the first read of 256 packed IDs?

**Keep the current decoder.** A [trial for consecutive nine-byte IDs](nine.patch)
turned a loss against Prost into a 1.72–1.73× win on that input. It also
made other reads slower. The trial missed the 3× target and the 1%
[regression limit](../../plan/world-class/README.md). The patches here
are for local experiments. The only Rust change in this study is a regression test.

For a service that reads every ID, compare **parse, read and drop**.
A parse-only benchmark can defer decoding. Here the generated Rust
consumers start from the same borrowed bytes, parse a new `Ids` message,
sum every `int64` with wrapping arithmetic and drop the message. The
driver checks the values and both re-encodings before timing. Cached
reads and parse-only cases have their own rows.

Run this from the repository root with Bash and Python 3.12 to see
all results without a build.

```sh
bash docs/evidence/packed-nine-20261213/replay.sh
```

## What happened on the two CPUs

These are **dev-loop** measurements on a shared Linux AMD EPYC 9V74.
Each table cell lists CPU 4 then CPU 2. The second batch run used four
times as many iterations. Each ratio is the median of 16 paired blocks.
A number above 1 favors the denominator. We compare against the faster
linked Prost 0.14.4 separately within each block and clock.

| Widths in bytes | Prost / current CPU time | Prost / trial CPU time | Current / trial CPU time |
| --- | ---: | ---: | ---: |
| 9 | 0.716 / 0.717 | 1.730 / 1.720 | 2.432 / 2.404 |
| 5–9 | 0.802 / 0.807 | 0.818 / 0.804 | 1.005 / 0.999 |
| 1–10 | 0.842 / 0.853 | 0.853 / 0.854 | 1.003 / 1.001 |

On nine-byte IDs, current pbrs took 2,002 / 1,977 ns of CPU time per
read. The trial took 826 / 828 ns. The quicker Prost build took
1,426 / 1,421 ns. Reaching 3× at that speed requires about **475 ns**.
The pbrs builds both requested four allocations totaling 5,496 bytes,
compared with seven totaling 4,064 bytes for Prost. Allocation probes
ran separately.

### How long can a single read take?

A separate [latency executable](latency.sh) times one warm operation
at a time. Each pair below is **p50 / p99 in ns**. The Prost column
uses the build linked with the trial. [Replay](tails.py) includes
both Prost builds. Each CPU recorded 16 blocks of 1,024 reads per
case and build with 2,048 warm-ups per process. The nearest-rank
percentiles include the empty timer cost of 20 / 31 ns.

| Widths | CPU | Current pbrs | Trial pbrs | Prost |
| --- | ---: | ---: | ---: | ---: |
| 9 | 4 | 1,963 / 3,826 | 851 / 2,263 | 1,412 / 2,814 |
| 9 | 2 | 1,963 / 3,805 | 842 / 2,303 | 1,412 / 2,824 |
| 5–9 | 4 | 1,473 / 3,104 | 1,513 / 3,144 | 1,222 / 2,754 |
| 5–9 | 2 | 1,472 / 3,114 | 1,513 / 3,125 | 1,222 / 2,674 |
| 1–10 | 4 | 1,322 / 2,994 | 1,442 / 3,065 | 1,142 / 2,544 |
| 1–10 | 2 | 1,322 / 2,934 | 1,433 / 3,035 | 1,142 / 2,534 |

The mixed-width change was small in the batch driver. In the individual
read driver its p50 rose about 9% on both CPUs. The binaries differ
and even unchanged Prost timings shifted across builds. Keep each
comparison within its driver. These samples cannot establish isolated
hardware performance or RPC latency.

## Why specialize this case?

A 16-byte window holds only one complete nine-byte ID when the next
ID also takes nine bytes. The mask `0xfeff` means only byte nine ends
a value. The current decoder calls `decode_wide_pair` 255 times
before reading the last ID in the scalar tail. The trial recognizes
that mask, consumes the run in a separate helper and hands any other
width back to the ordinary decoder.

| Simulated instructions per read | [Current](controls/base-1000.svg) | [Trial](controls/trial-1000.svg) |
| --- | ---: | ---: |
| Full operation | 37,881 | 13,740 |
| Validation | 1,340 | 1,340 |
| Bulk decode | 34,603 | 10,462 |
| Wide pair helper inside bulk decode | 18,870 | 0 |
| Nine-byte helper inside bulk decode | 0 | 10,227 |

[Callgrind](profile.sh) subtracts a 500-iteration window from 1,000
iterations and divides by 500. Rows overlap. The trial’s mask check in the
bulk loop raises the cost of reading five-, six-, seven- and eight-byte IDs
by 1.43–1.46% in simulated instructions, even when the helper never runs.

To test where to check the mask, each pilot put both decoders into one
executable with [one choice per bulk call](../packed-widths-20261213/dispatch.py).
These diagnostic CPU ratios compare current time to trial time in 32
paired blocks. Each version won all 32 nine-byte pairs.

| Placement | 9 | 5–9 | 1–10 | Short mixed |
| --- | ---: | ---: | ---: | ---: |
| [Inline one value](inline.patch) | 1.543 | 0.840 | 0.905 | 0.865 |
| [Loop in pair helper](loop.patch) | 2.249 | 0.955 | 0.985 | 1.004 |
| [Check after first pair attempt](after.patch) | 2.494 | 0.915 | 0.921 | 1.002 |
| [Check before calling pair helper](nine.patch) | 2.431 | 0.994 | 1.009 | 1.000 |

The last option gave up some nine-byte speed to keep mixed widths
close to the baseline. We used this version for separate builds.

## Why the trial stays out

[All 47 comparisons](summary.py) count a case at 3× only if both CPU
and elapsed time reach that median in both captures. A loss means at
least one clock fell below parity in each capture.

| Generated cases | Current at 3× | Trial at 3× | Current losses | Trial losses |
| --- | ---: | ---: | ---: | ---: |
| [23 controls](controls/) and [24 split-field cases](segments/) | 6 | 6 | 27 | 26 |
| [12 overlapping grouped cases](groups/) | 0 | 0 | 2 | 2 |

Six of the 47 repeatedly took over 1% longer than current pbrs on
at least one clock. The controls were `parse1`, `readnegative16`,
`readsix256` and `readvaried256`. The split-field cases were
`appendsingle16` and `readmixed256`. Five grouped cases also crossed
the limit. Unchanged Prost shifted by over 2% in 26/47 and 21/47 cases
respectively. Build layout may contribute, so a slowdown alone cannot
identify the responsible function.

[Helper counts](separate.json) show where the new path pays off.
For nine-byte IDs, one run call replaces 255 pair calls. At widths
1–10 the decoder now makes 79 pair calls and four run calls instead
of 83 pair calls. At widths 5–9 it makes 125 and seven instead of 132.
Neither mixed case saves a call.

**Next experiment.** Try selecting the run decoder once near the
start of a long packed field, after checking two consecutive windows.
Leave ordinary reads on the existing loop. Start with `readnine256`,
`readsix256`, `readlarge256` and `readrange256`. Include a field
that changes width halfway through, then repeat the full matrix and
check latency in both builds before shipping.

## Check the decoder

The [new Rust test](../../../src/wire.rs) compares packed `uint64`
decoding against a scalar reference for every 16-byte continuation
mask. It checks success or failure and all values emitted before an
error. Each mask runs alone, after a nine-byte ID, and with that
prefix plus three bytes that can finish the next ten-byte value.
That is 196,608 comparisons in a normal run. Miri samples the masks.
The optional Python peer check needs protoc 35.1 on `PATH` and
`protobuf==7.35.1` with the upb backend.

```sh
cargo test --locked -p pbrs --lib packed_u64_matches_scalar_for_every_continuation_mask
cargo test --locked -p pbrs --test runtime packed_uint64_pairs
python3 -B docs/evidence/packed-widths-20261213/peers.py
```

The [generated test](../../../tests/runtime.rs) covers `parse` and
`parse_bytes`. [protoc 35.1 and Python upb 7.35.1](../packed-widths-20261213/peers.py)
agreed on the bytes for 50 pairs and 50 edits, and rejected all 45
truncated fields. The [conformance summary](conformance.json) covers
the unchanged shipping decoder through edition 2023 at
[`4e2305f`](https://github.com/mingley/pure-protobuf/commit/4e2305f6754f00fcf5569a8dddf51fdbcb4d1547).
The separate experimental decoder passed 296 library, runtime and
repeated storage tests in a scratch checkout only.

## Capture fresh results

Keep [`ea0aed9`](https://github.com/mingley/pure-protobuf/commit/ea0aed9e9cf091480341965eb68485efd0d6c775)
available in the clone. The [builder](build.sh) extracts this baseline
into a new directory and checks the generated consumer sources against
the [previous study](../packed-widths-20261213/build.sh). We used
Rust 1.100.0, thin LTO, one codegen unit, protoc 35.1, Python 3.12,
GNU patch, taskset and Valgrind 3.24. Choose an allowed `REPEAT_CPU`
other than the highest numbered one, which runs the first capture.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-nine-20261213/replay.sh "$work/run"
```

Each two-block pair alternates peer and revision order. The longer
batch capture repeats the timings only. The single-read samples use
the same count on each CPU. This experiment covers generated Rust
bindings on x86-64. Arm, direct upb C and C++ kernel comparisons,
reflection, gRPC endpoints and production qualification remain open.
