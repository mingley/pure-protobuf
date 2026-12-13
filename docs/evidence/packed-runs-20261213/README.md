# How the order of packed integer IDs affects a full read

At [`77b9daa`](https://github.com/mingley/pure-protobuf/commit/77b9daac24135312a11b72a2e78ce4a29c20848f)
the median process CPU time to parse and sum the same 256 values with
pbrs ranged from **763 to 864 ns per message**. Across seven orders the
median speed was **1.18–1.36× Prost** in the initial executable. None reached the [3× target](../../benchmark-contract.md#product-performance-targets).
These are local dev-loop measurements on one shared x86-64 host.

## What changed between messages

A negative `int64` takes ten bytes on the wire. The earlier
[blend generator](../packed-decode-20261211/inputs.patch) produces one
negative ID every fourth value. It never puts two next to each other.
A batch of only negative IDs has the opposite problem when evaluating how
often a decoder can stay in the same loop.

The [new driver](groups.rs) takes the same 64 negative and 192 short IDs
and writes groups of `n` negatives followed by `3n` short IDs. It keeps
the order within each set. Every message contains one packed field and
occupies 943 bytes including the tag and length. Longer negative runs also
lengthen the short runs. This measures the effect of grouping the two
kinds of values together. It cannot attribute all the change to one kind.

Both generated consumers start with the same borrowed byte slice. Each
iteration parses a fresh message, visits all IDs, computes a wrapping sum
and drops the message. Before timing, the driver checks the sorted multiset,
group boundaries, both encoders, every decoded value in order, both sums
and the re-encoded bytes. The measurement includes validation and the
first read of any deferred values.

## Shipping code

Median CPU nanoseconds per message on CPU 4. The last column gives median
paired Prost time divided by pbrs time on CPU 4 and again on CPU 2.
Higher ratios favor pbrs. The [first capture](current/paired.json.gz) and
[longer repeat](current/repeat.json.gz) also contain elapsed times and
individual latency samples.

| Negative IDs per run | pbrs ns | Prost ns | CPU ratio on the two captures |
| ---: | ---: | ---: | ---: |
| 1 | 864 | 1,004 | 1.176× / 1.179× |
| 2 | 796 | 1,016 | 1.273× / 1.270× |
| 4 | 792 | 1,028 | 1.305× / 1.330× |
| 8 | 772 | 1,023 | 1.330× / 1.321× |
| 16 | 771 | 1,036 | 1.342× / 1.332× |
| 32 | 764 | 1,034 | 1.347× / 1.357× |
| 64 | 763 | 1,041 | 1.360× / 1.360× |

- The seven cases each requested 4 allocations and 4,136 bytes with pbrs,
  7 and 4,064 with Prost. Counts include reallocations at the new size.
  Requested bytes differ from peak or retained memory. Grouping reduced
  simulated instructions for pbrs from 15,458 to 14,147 between the extremes.
- **Tails vary.** For isolated negative IDs the pbrs p50 was 851 ns on
  both CPUs. Its p99 moved from 1,352 to 891 ns. Prost's p50 was 992 ns
  on both, with p99 of 1,041 and 1,031 ns. The p99 winner changed.
- The five additional cases check the original blend at a different
  starting offset, strict alternation, widths from one to ten bytes, all
  negative IDs and all two-byte IDs. Only the two-byte case exceeded 3×
  on both clocks in both captures. The varying-width case lost to Prost
  on both CPUs at 0.95×. The alternating case reached 1.07–1.08×.

## Why neither loop shipped

On all-negative IDs the [original profile](current/base-1000.svg)
places 22,362 of 25,953 simulated instructions in the bulk decoder.
Both patches enter a separate loop after a valid ten-byte value.
The [direct trial](direct/loop.patch) enters immediately. The
[guarded trial](guarded/loop.patch) first checks for a second ten-byte
value and six continuation bytes of a third. Every value consumed
by the helper still needs its own terminator and overflow checks.

The table gives median CPU time on the current code divided by time on
the trial. Each cell shows the two captures. Below 1 means a slowdown.
[Direct samples](direct/groups/) · [Guarded samples](guarded/groups/)

| Input | Direct | Guarded |
| --- | ---: | ---: |
| 1 negative per run | 0.958 / 0.971 | 0.973 / 0.978 |
| 2 | 0.956 / 0.950 | 0.977 / 0.968 |
| 4 | 1.025 / 1.022 | 1.034 / 1.012 |
| 64 | 1.134 / 1.129 | 1.160 / 1.161 |
| Strict alternation | 0.943 / 0.937 | 0.989 / 0.985 |
| All negative | 1.395 / 1.403 | 1.446 / 1.449 |

The [direct](direct/trial-1000.svg) and [guarded](guarded/trial-1000.svg)
loops reduced the all-negative instruction count to 16,069 and 16,090.
The best trial reached 1.62–1.63× the faster linked Prost there.
Both lost more than the [1% limit](../../plan/world-class/README.md#scoreboard)
on groups of one and two, strict alternation and the original blend.
They also slowed reads of 256 IDs split across two packed fields in
both captures. [Direct split samples](direct/segments/) · [Guarded split samples](guarded/segments/)

**Check the peer before counting a win.** When we linked the guarded trial,
Prost itself ran faster on two-byte IDs. Against the faster Prost in each
pair, the unchanged pbrs build reached **2.67× and 2.69×** instead of the
3.25× and 3.26× seen in the initial executable. The guarded trial reached
2.84× and 2.82×. This case remains open.

A separate [control executable](guarded/controls/) measured a cached
sum that bypasses the decoder. Its CPU median moved from 27 to 42 ns
in the first capture and 28 to 41 ns in the repeat while the instruction
count stayed at 484. Code placement could contribute. The measurements
alone cannot identify the cause. [Direct controls](direct/controls/)

## Next experiment

Profile `readrange256` by width and transitions between widths. It loses
to Prost even in the initial executable. Compare a change to
`decode_wide_pair` with both decoders in
[one executable](../packed-wide-payload-20261212/README.md#comparing-both-branches-in-one-executable)
first, then in independent builds. Keep the two-byte, cached, alternating,
grouped and split controls. Require the complete
[47-case screen](../packed-ten-byte-20261212/README.md#replay) and normal
correctness gates before changing the runtime.

## Replay

From the repository root, verify the archived samples and print every row.

```sh
d=docs/evidence/packed-runs-20261213
bash "$d/replay.sh"
```

For a fresh Linux capture, use Rust 1.100.0, protoc 35.1, Python 3.12,
GNU patch, taskset and Valgrind 3.24. Fetch the
[proof consumer](../../../tests/proof/codec_benchmark/Cargo.toml) dependencies
first. Select two available CPUs. The first capture pins itself to the
highest CPU in its affinity mask. Set `REPEAT_CPU` to another allowed CPU.
Each command needs a fresh child directory.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash "$d/replay.sh" current "$work/current"
REPEAT_CPU=2 bash "$d/replay.sh" direct "$work/direct"
REPEAT_CPU=2 bash "$d/replay.sh" guarded "$work/guarded"
```

The [builder](build.sh) reads a Git archive of `77b9daa` and applies
each patch only inside its own output directory. Keep the baseline commit
available in the local clone. The archived groups used a fresh baseline.
The controls and segments used the [prior build](../packed-ten-byte-20261212/README.md#replay)
from `0c9f4b3`. Only tests changed in those compiled sources. The harness
verifies both control driver hashes. A fresh run rebuilds both sides.

## Measurement limits

- The shared AMD EPYC 9V74 ran the first and repeat captures on logical
  CPUs 4 and 2. Both used Rust's release profile with thin LTO, one
  codegen unit and Prost 0.14.4. Each capture shuffles cases and
  alternates peer order across 16 paired blocks. Group windows contain
  6,000 operations and the repeat uses 24,000. CPU time comes from
  `CLOCK_PROCESS_CPUTIME_ID` and elapsed time from `Instant`.
- [Current measurements](reads.py) time individual operations separately.
  Each p50 and p99 is the nearest rank among 8 × 1,024 warmed reads per
  case and peer on each CPU. They include timing overhead. The empty
  clock control measured 20 ns at p50 and 31 ns at p99 on both CPUs.
  Inputs are fixed and warm. These tails do not describe cold reads,
  concurrent callers or network latency.
- [Patch comparisons](screen.py) alternate both revision and peer order.
  Check the final table for each suite. It uses the faster linked Prost
  independently per block and clock. The five extra controls and five
  split cases are a subset of the older regression matrix. The rejected
  trials have no individual latency samples or conformance qualification.
- Allocation probes use separate executables. Callgrind estimates
  instructions per operation from the difference between 1,000 and 500
  iterations in the same window. The profiles are inclusive.
  No Arm, hardware counter, gRPC or direct C and C++ results are implied.
