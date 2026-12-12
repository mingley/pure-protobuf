# First read of wide packed integers

**PK-04o · December 12, 2026 · local dev-loop measurements**

**Keep the existing decoder.** The best experiment read 256 five- to
nine-byte IDs **1.40× as fast as current pbrs** and **1.13× as fast as
Prost**. Three split-field workloads slowed by more than 1% on both
CPUs. All three patches stay here for investigation. The decoder on
`main` is unchanged.
[`afff8e1`](https://github.com/mingley/pure-protobuf/commit/afff8e1afc271a449981866dbea78d4452f86b5b)
adds the regression tests.

[Read the IDs in Rust](../../benchmarks.md#read-packed-integers-from-a-complete-message) ·
[See the losses](#why-the-patches-stay-out) ·
[Replay the results](#replay) · [Next experiment](#next-experiment)

## Where the time went

The [previous change](../packed-validate-20261212/README.md) reduced
validation cost. A first read still decodes the IDs. In the
[baseline profile](base.svg), the bulk decoder accounted for 24,071
of 26,819 simulated instructions. Validation accounted for 998.
Summing the same list again took just 484. Keeping consecutive wide
values inside the decoding loop could avoid returning to the general
decoder after every pair.

The generated `Ids` consumer parses the same borrowed bytes and sums
all 256 `int64` values in both libraries. The table uses median process
CPU time per operation in the first capture. Ratios are medians of
paired ratios in the first and longer captures. For the Prost ratio
we divide
the faster linked Prost time in each block by the candidate time.

| Decoder | CPU ns before → after | Simulated instructions | Gain over pbrs | Speed vs Prost |
| --- | ---: | ---: | ---: | ---: |
| [Stay in the wide loop](loop/change.patch) | 1,513 → 1,221 | [20,628](loop/profile.json) | 1.23× / 1.24× | 1.00× / 1.00× |
| [Pack both eight-byte halves](compact/change.patch) | 1,556 → 1,119 | [16,943](compact/profile.json) | 1.39× / 1.36× | 1.07× / 1.07× |
| [Reuse the checked window](reuse/change.patch) | 1,535 → 1,106 | [16,944](reuse/profile.json) | 1.40× / 1.40× | 1.13× / 1.13× |

All four decoders requested 4 allocations and 4,968 bytes on this
case. Allocation counts and bytes were unchanged across all 47 cases.
The [baseline counts](base.json) and the profiles for the
[loop](loop/profile.svg), [compact](compact/profile.svg) and
[reuse](reuse/profile.svg) variants show inclusive costs. With window
reuse, the bulk decoder dropped to 14,196
instructions. Its inner helper now covers the whole run, so its share
of the cost changes along with its job.

## Why the patches stay out

The [gate](../../plan/world-class/README.md#scoreboard) requires a
targeted improvement of at least 2% in instructions or allocations
and no primary regression above 1%.

- **Loop.** Reading two IDs took 1,174 instructions, up from 1,152
  (+1.91%). A one-ID parse also slowed on both CPUs.
- **Compact.** The two-ID cost fell to 1,160. Reading an already
  decoded list took about 42 ns, up from 28 ns. Both linked Prost
  copies also differed on this control. Neither library decodes
  varints during that sum.
- **Reuse.** The two-ID cost was 1,161 (+0.78%). The following CPU
  losses repeated. Elapsed time agreed. The [23 width and size
  controls](reuse/controls/) and [24 layout cases](reuse/segments/)
  also include all isolated misses.

| Layout case | CPU cost increase, first / longer | Instructions, both builds |
| --- | ---: | ---: |
| Parse 16 IDs in two runs, sum and append | 1.25% / 1.18% | 3,349 |
| Parse 256 IDs in eight runs | 1.31% / 1.33% | 19,563 |
| Parse and sum 256 IDs in eight runs | 1.33% / 1.16% | 20,047 |

Only **6/47** cases reached median 3× Prost on both clocks in both
captures with reuse. **23/47** fell below parity on at least one
clock in both captures. Reading two wide IDs reached 0.38×.
Reading 16 reached 0.78×. Reading 256 nine-byte IDs reached
0.88–0.90×. Keep `controls/readeight256` (eight-byte IDs) separate
from `segments/readeight256` (eight runs of mixed IDs).

## Comparing both branches in one executable

The same 30-byte vector sum loop in the cached pbrs getter started at
offset 32, 0, 48 and 0 modulo 64 in the baseline, loop, compact and
reuse executables. Its machine code was identical. Placement is a
possible confounder. This observation does not establish causality.

[The diagnostic](dispatch.py) builds both bulk decoders into one copy
of each consumer. It selects a branch once per process and checks the
selection on entry to bulk decoding. All [32 paired blocks](linked.json)
favored reuse on both the mixed wide and all-nine-byte reads.
The three split-field losses shrank below 1%. The sequential parse
control still missed by 1.03% on elapsed time. This diagnostic changes
the binary and adds dispatch overhead. The separate builds determine
the decision.

| Case | Base / reuse CPU | Base / reuse elapsed | Faster CPU pairs |
| --- | ---: | ---: | ---: |
| Read 256 wide IDs | 1.3901× | 1.3897× | 32/32 |
| Read 256 nine-byte IDs | 1.2309× | 1.2310× | 32/32 |
| Sum cached 256 wide IDs | 0.9963× | 0.9958× | 15/32 |
| Parse 256 sequential IDs | 0.9913× | 0.9898× | 14/32 |
| Append after two runs | 1.0032× | 1.0033× | 18/32 |
| Parse eight runs | 0.9947× | 0.9947× | 12/32 |
| Read eight runs | 0.9950× | 0.9952× | 12/32 |

## Compatibility

The [scalar check](../../../src/wire.rs) covers seven integer and
boolean codecs. It checks distinct payload groups across the eight-byte
split and the prefix retained when a tenth byte overflows. The
[generated Rust test](../../../tests/runtime.rs) reads both borrowed
and shared input, serializes, appends 42 and checks the new bytes.
A seven-byte and a nine-byte value fill the first window. Two more
nine-byte values leave a negative ID in a 15-byte tail or a full
16-byte window. C++ protoc 35.1 and Python upb 7.35.1 agreed on
the values and encoding of both fixtures before and after the edit.
The [known overflow difference](../packed-validate-20261212/README.md#compatibility)
remains.

```sh
cargo test --locked -p pbrs --lib packed_decode
cargo test --locked -p pbrs --test runtime packed_wide_int64
# With protoc 35.1 on PATH and Python protobuf 7.35.1 using upb
python3 -B docs/evidence/packed-wide-payload-20261212/peers.py
```

On the test commit `afff8e1`, the focused suites passed 354 tests
on Rust 1.100 and 293 on Rust 1.85. The no-default-features build
passed 10 storage tests. All 13 bundled bindings regenerated cleanly.
The shared Rust suites passed 248 tests with five file and two scoped
exclusions, plus six shim tests. See the
[exact compatibility commands](../packed-validate-20261212/README.md#compatibility).

[Google conformance](conformance.json) on that same clean commit
passed 5,631 binary and JSON cases and 909 text cases in each of
two required runs and one recommended run. The pinned runner covers
through Edition 2023. These results apply to the unchanged production
decoder. The experimental patches have separate local checks only.

## Replay

From a checkout, use Bash and Python 3.11 or later to inspect all
samples without rebuilding. For a quick look at the diagnostic alone,
run the second command.

```sh
d=docs/evidence/packed-wide-payload-20261212
bash "$d/replay.sh"
python3 -B "$d/linked.py" "$d/linked.json"
```

For fresh measurements use the [locked proof consumer](../../../tests/proof/codec_benchmark/Cargo.toml),
Rust 1.100.0, protoc 35.1, GNU patch and Valgrind 3.24 on Linux.
Choose available CPUs and a new directory. Replace `reuse` with `loop`
or `compact` to build either earlier trial. The `linked` mode builds
the diagnostic only. All patches apply in a temporary Git index.

```sh
work=$(mktemp -d)
REPEAT_CPU=2 taskset -c 4 bash "$d/replay.sh" reuse "$work/reuse"
taskset -c 4 bash "$d/replay.sh" linked "$work/linked"
```

We reused the [baseline binaries](../packed-validate-20261212/combined/)
from `0c9f4b3`. The comparison base
[`a823f80`](https://github.com/mingley/pure-protobuf/commit/a823f8080928ff12589c7953294f96f8b94efb64)
has identical runtime and proof sources. Adjacent JSON records executable hashes
and cgroup counters. No throttling was recorded. Each regular
capture has 16 shuffled blocks in
alternating order. CPU 2 ran four times the iterations of CPU 4.
Callgrind counts subtract 500 iterations from 1,000 inside
`packed_window`. Allocation probes run in separate executables.

These are batch measurements on one shared AMD EPYC 9V74 host.
Hardware instruction counts, per-operation tails, Arm results, RPC throughput
and direct C or C++ kernel timings remain unmeasured here.

## Next experiment

Use `reuse` to compare complete generated consumers under several
independent links. Keep the branch diagnostic as a control. Start with
`segments/appendsplit16`, `segments/parseeight256` and
`segments/readeight256`. Check the cached sum and the two-ID case,
then repeat all 47 cases with the original guard. Do not tune alignment
to a single benchmark binary. Keep these patches out of the runtime
until the separate builds pass.
