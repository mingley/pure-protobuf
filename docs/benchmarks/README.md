# Performance at a glance

**December 16, 2026** · [1.5× target](#target-coverage) · [Reproduce](running.md) · [SX commands](../../bench/sx/README.md) · [All studies](../benchmarks.md) · [Open gaps](../gap-audit.md)

| What you run | pbrs | Comparison | Result |
| --- | ---: | ---: | --- |
| [Generated Rust · 140 comparisons](#generated-rust) | **70 wins** | 60 Prost wins | 10 varied across runs |
| [Generated Rust · parse and sum 64 KiB of shared fixed32](#packed-fixed32) | **2.93 µs** | 22.05 µs Prost | 7.49× on paired CPU |
| [SX codec · 10 operations](#sx-workloads) | **10 wins** | 0 Prost wins | pbrs in both driver orders |
| [SX · parse and read every field](#reading-every-sx-field) | 1 faster median | **3 faster medians** for Prost | Nested and Large, shared inputs and slices |
| [gRPC client · unary against Tonic](#grpc-with-the-same-codec) | **58,188/s** | 47,400/s Tonic | pbrs-grpc |
| [gRPC server · unary with a pbrs client](#grpc-with-the-same-codec) | **82,023/s** | 58,188/s Tonic | pbrs-grpc |
| [gRPC server · four replies with a pbrs client](#grpc-with-the-same-codec) | 39,075/s | **48,645/s** Tonic | Tonic |
| [gRPC over TLS · four replies, both ends](#grpc-with-the-same-codec) | 932 µs p99 | **741 µs** p99 Tonic | Tonic |
| [SX server · one core](#grpc-server-vs-tonic-0149) | **7 paired medians** | 1 Tonic paired median | 3/8 reached 1.5× throughput in every repeat |
| [SX client · Tonic server](#grpc-client-vs-tonic-0149) | **7 paired medians** | 1 Tonic paired median | 3/8 paired medians vs raw h2 |
| [SX unary client · grpc-go on three cores](#unary-client-update) | **16 wins** | 0 Tonic wins | 1.11–1.42× paired median throughput |
| [SX unary client · grpc-go on one core](#unary-client-update) | **12 wins** | 4 Tonic wins | 0.995–1.266× paired median throughput |
| [SX client · earlier full set against grpc-go](#grpc-go-server) | **7 paired medians** | 1 Tonic paired median | 15/24 pairs vs Tonic, 3/8 paired medians vs raw h2 |
| [Google kernel · write 120 int64s](#google-wire-kernel) | **297 ns** | 341 ns C upb | 1.15× on paired CPU |
| [Google kernel · write a mixed message](#google-wire-kernel) | 1,007 ns | **852 ns** C upb | 0.84× on paired CPU |
| [Google kernel · parse 256 booleans](#google-wire-kernel) | **217 ns** | 514 ns C upb | 2.37× on paired CPU |
| [Google kernel · parse 1,024 empty byte strings](../evidence/kernel-neighbor-copies/table.md) | **0.52 µs** | 9.77 µs C upb | 18.74× on paired CPU |
| [Google kernel · parse 1,024 × 8 B, 26 distinct](../evidence/kernel-neighbor-copies/README.md) | **4.89 µs** | 10.12 µs C upb | 2.07× on paired CPU |
| [Google kernel · parse 1,024 × 8 B, draws from 32 labels](../evidence/kernel-neighbor-copies/README.md) | **5.08 µs** | 10.09 µs C upb | 2.00× on paired CPU |
| [Google kernel · parse 1,024 × 8 B, all distinct](../evidence/kernel-neighbor-copies/README.md) | 21.94 µs | **10.02 µs** C upb | 0.46× on paired CPU |
| [Google kernel · parse 1,024 values, every eighth empty](../evidence/kernel-neighbor-copies/README.md) | 20.05 µs | **10.16 µs** C upb | 0.51× on paired CPU |
| [Google kernel · clone 256 fixed64](#google-wire-kernel) | **177 ns** | 935 ns C upb | 5.28× on paired CPU |
| [Google kernel · clone 1,024 × 8 B, 26 distinct](../evidence/kernel-neighbor-copies/README.md) | **3.26 µs** | 6.61 µs C upb | 2.02× on paired CPU |
| [Google kernel · clone 1,024 × 8 B, draws from 32 labels](../evidence/kernel-neighbor-copies/README.md) | **4.07 µs** | 6.52 µs C upb | 1.58× on paired CPU |
| [Google kernel · clone 1,024 × 8 B, all distinct](../evidence/kernel-neighbor-copies/README.md) | 27.41 µs | **6.57 µs** C upb | 0.24× on paired CPU |
| [Google kernel · clone 1,024 × 8 B, 512 adjacent pairs](../evidence/kernel-neighbor-copies/README.md) | 17.49 µs | **6.54 µs** C upb | 0.37× on paired CPU |
| [Google kernel · write 256 fixed64](#google-wire-kernel) | 160 ns | 159 ns C upb | Near even |
| [Google kernel · replace first of 256 fixed64](#google-wire-kernel) | 3.55 ns | **1.63 ns** typed C upb | C upb |
| [Reflection · 16 ignored fields, p50](#reflection) | 2,729 ns | **1,242 ns** prost-reflect | prost-reflect |

Each row links to the last measured revision for that workload. These are
local measurements on different builds. Compare within a row. The non-SX gRPC
rates use plaintext and eight calls in flight. Higher
rates and lower times are better. No workload has completed the
[multi-host qualification](../benchmark-contract.md).

## Target coverage

Run `python3 -B docs/benchmarks/targets.py --summary` to reproduce this table.
Use [`--overview`](targets.py) for all comparisons or `--cases` for the slowest cases first.
The minimum is **1.5× on every matching workload**. We also track 2× and 3× as stretch goals.

These cases cleared **1.5× in every local repeat**, including applicable
controls. A median win alone can still miss this target.

| Comparison | Measure | Cases at target |
| --- | --- | ---: |
| [Google kernel vs C upb 35.1](#google-wire-kernel) | Parse CPU | 5/57 |
| [Google kernel vs C upb 35.1](#google-wire-kernel) | Deep clone CPU | 10/57 |
| [Rust bindings vs Prost 0.14.4](#generated-rust) | Time | 33/140 |
| [Packed fixed32 vs Prost 0.14.4](#packed-fixed32) | Time | 80/80 |
| [Server vs Tonic 0.14.6](#grpc-with-the-same-codec) | Throughput | 0/8 |
| [Client vs Tonic 0.14.6](#grpc-with-the-same-codec) | Throughput | 0/8 |
| [SX vs Prost 0.14.6](#sx-workloads) | Time | 6/10 |

<details>
<summary>All comparisons, including individual pairs, historical builds, p99 and stretch goals</summary>

Local results only. Throughput uses pbrs / peer. Time, latency and CPU use peer / pbrs.
The target is 1.5× in every repeat before rounding. Pair counts show individual repeats.
RPC p99 uses each endpoint's achieved rate. Equal-load latency, throughput at a shared p99 limit and independent-host qualification remain open.

| Comparison | Measure | ≥1.5× every repeat | ≥1.5× pairs | p99 ≤ ⅔ every repeat | ≥2× every repeat | ≥3× every repeat |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Prost 0.14.4 | time | 33/140 | 108/420 | — | 12/140 | 7/140 |
| Prost 0.14.4 · mutation | time | 3/4 | 9/12 | — | 0/4 | 0/4 |
| Prost 0.14.4 · nested | CPU | 0/8 | 0/64 | — | 0/8 | 0/8 |
| Prost 0.14.4 · packed IDs | CPU | 6/22 | 96/352 | — | 3/22 | 2/22 |
| Prost 0.14.4 · fixed32 | time | 80/80 | 1280/1280 | — | 76/80 | 74/80 |
| Prost 0.14.4 · small messages | CPU | 0/14 | 6/672 | — | 0/14 | 0/14 |
| Prost 0.14.4 · string setters | CPU | 0/24 | 15/2304 | — | 0/24 | 0/24 |
| C upb 35.1 · parse · numeric · 627a9bd | CPU | 1/21 | 48/1176 | — | 0/21 | 0/21 |
| C upb 35.1 · parse · bytes · 627a9bd | CPU | 1/23 | 166/1272 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · 627a9bd | CPU | 3/13 | 309/744 | — | 2/13 | 2/13 |
| C upb 35.1 · clone · numeric · 627a9bd | CPU | 5/21 | 240/1176 | — | 5/21 | 2/21 |
| C upb 35.1 · clone · bytes · 627a9bd | CPU | 2/23 | 129/1272 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · 627a9bd | CPU | 3/13 | 641/1392 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · numeric · fed8b67 | CPU | 1/21 | 48/1176 | — | 1/21 | 0/21 |
| C upb 35.1 · parse · bytes · fed8b67 | CPU | 1/23 | 168/1320 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · fed8b67 | CPU | 2/13 | 355/792 | — | 1/13 | 1/13 |
| C upb 35.1 · clone · numeric · fed8b67 | CPU | 4/21 | 287/1176 | — | 4/21 | 2/21 |
| C upb 35.1 · clone · bytes · fed8b67 | CPU | 1/23 | 144/1296 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · fed8b67 | CPU | 1/13 | 606/1320 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · numeric · 1f71a0b | CPU | 0/21 | 47/1224 | — | 0/21 | 0/21 |
| C upb 35.1 · parse · bytes · 1f71a0b | CPU | 2/23 | 143/1176 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · 1f71a0b | CPU | 5/13 | 287/672 | — | 2/13 | 2/13 |
| C upb 35.1 · clone · numeric · 1f71a0b | CPU | 5/21 | 240/1128 | — | 4/21 | 3/21 |
| C upb 35.1 · clone · bytes · 1f71a0b | CPU | 2/23 | 121/1416 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · 1f71a0b | CPU | 4/13 | 593/1392 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · numeric · 80f64fe | CPU | 1/21 | 73/1320 | — | 1/21 | 0/21 |
| C upb 35.1 · parse · bytes · 80f64fe | CPU | 1/23 | 141/1272 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · 80f64fe | CPU | 3/13 | 287/696 | — | 2/13 | 1/13 |
| C upb 35.1 · clone · numeric · 80f64fe | CPU | 5/21 | 264/1176 | — | 5/21 | 2/21 |
| C upb 35.1 · clone · bytes · 80f64fe | CPU | 2/23 | 101/1248 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · 80f64fe | CPU | 3/13 | 526/1320 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · numeric · b50394a | CPU | 1/21 | 48/1080 | — | 1/21 | 0/21 |
| C upb 35.1 · parse · bytes · b50394a | CPU | 1/23 | 140/1272 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · b50394a | CPU | 3/13 | 237/648 | — | 2/13 | 1/13 |
| C upb 35.1 · clone · numeric · b50394a | CPU | 5/21 | 264/1104 | — | 5/21 | 2/21 |
| C upb 35.1 · clone · bytes · b50394a | CPU | 1/23 | 123/1200 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · b50394a | CPU | 4/13 | 551/1344 | — | 1/13 | 0/13 |
| C upb 35.1 · parse · numeric · df02f89 | CPU | 1/21 | 49/1248 | — | 1/21 | 0/21 |
| C upb 35.1 · parse · bytes · df02f89 | CPU | 1/23 | 142/1320 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · df02f89 | CPU | 1/13 | 233/648 | — | 1/13 | 1/13 |
| C upb 35.1 · clone · numeric · df02f89 | CPU | 5/21 | 288/1152 | — | 5/21 | 2/21 |
| C upb 35.1 · clone · bytes · df02f89 | CPU | 1/23 | 145/1488 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · df02f89 | CPU | 1/13 | 259/744 | — | 1/13 | 0/13 |
| C upb 35.1 · parse · numeric · fd2a25f | CPU | 1/21 | 48/1200 | — | 1/21 | 0/21 |
| C upb 35.1 · parse · bytes · fd2a25f | CPU | 2/23 | 142/1248 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · fd2a25f | CPU | 3/13 | 238/768 | — | 2/13 | 1/13 |
| C upb 35.1 · clone · numeric · fd2a25f | CPU | 5/21 | 241/1200 | — | 4/21 | 2/21 |
| C upb 35.1 · clone · bytes · fd2a25f | CPU | 1/23 | 101/1296 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · fd2a25f | CPU | 1/13 | 234/744 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · numeric · 71f38e3 | CPU | 1/21 | 50/1152 | — | 0/21 | 0/21 |
| C upb 35.1 · parse · bytes · 71f38e3 | CPU | 2/23 | 140/1176 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · extras · 71f38e3 | CPU | 3/13 | 236/672 | — | 2/13 | 1/13 |
| C upb 35.1 · clone · numeric · 71f38e3 | CPU | 5/21 | 240/1176 | — | 3/21 | 2/21 |
| C upb 35.1 · clone · bytes · 71f38e3 | CPU | 1/23 | 50/1296 | — | 1/23 | 1/23 |
| C upb 35.1 · clone · extras · 71f38e3 | CPU | 1/13 | 49/648 | — | 1/13 | 1/13 |
| C upb 35.1 · parse · df454c0 | CPU | 1/21 | 50/1080 | — | 0/21 | 0/21 |
| C upb 35.1 · bytes and strings · df454c0 | CPU | 1/23 | 84/1152 | — | 1/23 | 1/23 |
| C upb 35.1 · parse · b0aa4ac | CPU | 1/25 | 74/1104 | — | 0/25 | 0/25 |
| C upb 35.1 · bytes and strings · b0aa4ac | CPU | 1/23 | 54/1080 | — | 0/23 | 0/23 |
| C upb 35.1 · packed int64 · a1d77f9 | CPU | 0/24 | 24/672 | — | 0/24 | 0/24 |
| C upb 35.1 · write | CPU | 0/9 | 54/432 | — | 0/9 | 0/9 |
| C upb 35.1 · indexed set | CPU | 0/13 | 0/208 | — | 0/13 | 0/13 |
| C upb 35.1 · mutable views | CPU | 0/4 | 1/192 | — | 0/4 | 0/4 |
| prost-reflect 0.16.5 | p50 | 0/76 | 0/912 | 0/76 | 0/76 | 0/76 |
| Tonic 0.14.6 · client | throughput | 0/8 | 6/32 | 0/8 | 0/8 | 0/8 |
| Tonic 0.14.6 · server | throughput | 0/8 | 4/32 | 0/8 | 0/8 | 0/8 |
| Tonic 0.14.6 · both | throughput | 1/4 | 8/16 | 0/4 | 0/4 | 0/4 |
| SX · Prost 0.14.6 | time | 6/10 | 42/60 | — | 4/10 | 2/10 |
| SX · Prost 0.14.6 · full reads | p50 | 0/4 | 0/24 | — | 0/4 | 0/4 |
| SX · Tonic 0.14.9 server | throughput | 3/8 | 12/24 | 0/8 | 0/8 | 0/8 |
| SX · Tonic 0.14.9 client → Tonic | throughput | 0/8 | 1/24 | 1/8 | 0/8 | 0/8 |
| SX · raw h2 → Tonic | throughput | 0/8 | 1/24 | 0/8 | 0/8 | 0/8 |
| SX · Tonic 0.14.9 client → grpc-go | throughput | 0/8 | 0/24 | 0/8 | 0/8 | 0/8 |
| SX · raw h2 → grpc-go | throughput | 0/8 | 0/24 | 0/8 | 0/8 | 0/8 |
| SX · Tonic 0.14.9 → grpc-go · unary follow-up | throughput | 0/4 | 0/16 | 0/4 | 0/4 | 0/4 |
| SX · Tonic 0.14.9 → grpc-go · three server cores | throughput | 0/4 | 1/16 | 0/4 | 0/4 | 0/4 |

In the three owned-output runs, 36/140, 36/140 and 36/140 comparisons reached 1.5×.

</details>

The [Prost survey](#generated-rust) includes one handwritten control.
Mutation reuses a buffer. [Reflection](#reflection) covers the 76 inputs
with matching output in both builds. [Endpoint swaps](#grpc-with-the-same-codec)
keep the other endpoint and the codec fixed. Both means replacing the two
endpoints together. [SX](#sx-workloads) uses reconstructed inputs. Raw h2
sends a prebuilt frame.

## Generated Rust

[December 14 · `754d694` · all 28 messages and 140 timings](../evidence/readme-20261214/README.md#all-28-message-fixtures) · [Reproduction](../evidence/readme-20261214/README.md#reproduce-the-comparison)

A win means the same library was faster in all three processes. The last
three columns require the target margin in **each** process.

| Operation | pbrs wins | Prost 0.14.4 wins | Mixed | ≥1.5× | ≥2× | ≥3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First encode after parsing | 18 | 8 | 2 | 9 | 4 | 3 |
| Repeated encode | 16 | 8 | 4 | 8 | 2 | 1 |
| Owned decode | 17 | 10 | 1 | 8 | 3 | 1 |
| Decode and read all fields | 15 | 11 | 2 | 6 | 2 | 1 |
| Build from scratch | 4 | 23 | 1 | 2 | 1 | 1 |
| **Total** | **70** | **60** | **10** | **33** | **12** | **7** |

For [256 packed IDs](../evidence/readme-20261214/README.md#protobuf-with-owned-output),
the first encode took **76 vs 969 ns**, decode and sum took **248 vs
767 ns**, and building from scratch took **100 vs 57 ns**. pbrs can
reuse packed data after parsing. A fresh build cannot.

**Small messages** · [All 14 cases, controls and raw results](../evidence/typed-serialize-20261216/empty/README.md)

| First encode · median CPU | pbrs `850f38e` | Prost 0.14.4 | Earlier pbrs |
| --- | ---: | ---: | ---: |
| Empty | 1.71 ns | **0.69 ns** | 9.12 ns |
| ID of 7 | 18.66 ns | **9.52 ns** | 19.24 ns |
| Three-byte name | **20.76 ns** | 20.86 ns | 21.28 ns |
| 80-byte name | **23.14 ns** | 29.05 ns | 22.93 ns |

Each peer returns an owned vector. Empty improved in 48/48 pairs against
earlier pbrs. Prost’s empty type has no fields or storage. Empty construction
took 0.56 vs 0.30 ns before. In a [separate caller](../evidence/typed-serialize-20261216/empty/README.md#reading-the-bytes-immediately)
that reads the bytes immediately, the 80-byte name used 3.2% more CPU than
before. Keep these local comparisons separate from the 140-case survey.

**String setters** · [All 30 inputs and 96 paired measurements](../evidence/owned-string-inputs/README.md)

| Build a name and drop it · CPU | pbrs `e4daeed` | Prost 0.14.4 | Earlier pbrs |
| --- | ---: | ---: | ---: |
| Borrowed `Cow`, 26 B | **12.05 ns** | 13.07 ns | 11.32 ns |
| Owned `Cow`, 80 B | 13.76 ns | **12.04 ns** | 21.26 ns |
| `Box<str>`, 80 B | 13.63 ns | **11.00 ns** | 22.29 ns |
| `Box<str>`, 4 KiB | 87.72 ns | **85.08 ns** | 202.76 ns |

Long, exact-size inputs save one allocation. Borrowed 26-byte values
used 5.8% more CPU than before in paired runs. Six spare-capacity controls
stay outside the target counts because the two libraries retain different
amounts of memory.

**Packed IDs.** [Building and serializing 16 IDs](../evidence/packed-first-write-20261216/README.md)
now takes five allocations, down from six. Prost is still slightly faster
on that operation. Parsing and dropping the message skips most of the
work of reading its IDs, so the second row also sums every value.

For each operation, the table uses the latest complete set of 16 pairs
against Prost 0.14.4. [`68e6b13`](../evidence/packed-first-write-20261216/README.md)
covers 14 operations including first writes, parsing and the 16-ID build.
[`e251466`](../evidence/packed-push-20261216/README.md) supplies the other
eight, including the sum, the 256-ID build and the first push. Both
studies use generated Rust without bundled conformance messages.

| Operation | pbrs ns | Prost ns | Prost / pbrs |
| --- | ---: | ---: | ---: |
| Parse 256 IDs and drop | **70.69** | 914.00 | 12.66× |
| Parse and sum all 256 IDs | **239.75** | 908.16 | 3.76× |
| Build 256 IDs from a constant range | 80.79 | **52.88** | 0.66× |
| Build 16 IDs from a constant range | 31.70 | **8.21** | 0.26× |
| Push one ID into a fresh message | 24.10 | **20.11** | 0.85× |
| Build and serialize 9 IDs | 73.33 | **52.75** | 0.72× |
| Build and serialize 16 IDs | 79.12 | **77.39** | 0.98× |

**Why keep the current setter?** [Inlining it](../evidence/packed-inline-20261216/README.md)
cut 16-ID construction from 31.65 to 22.89 ns. In two application
builds the same change made parsing 16 IDs cost 4.43% and 3.80% more
CPU. The trial stays out of the generator.

**Building a nested message.** In a [separate eight-case comparison](../evidence/child-setters/README.md)
on `8c5b24b`, generated setters reduced median CPU for building a
depth-four message from 133 to 89 ns. Prost 0.14.4 took 28 ns.
Depth eight fell from 294 to 202 ns against 65 ns for Prost.
The original 140 comparisons above keep their own revision.

[Cloning an SX Large message](../evidence/sx-packed-clone/README.md)
after reading every record used 4,003 allocation requests against 3,003
for Prost 0.14.6. The unread clone used 3,003 on both sides.

### Packed fixed32

[December 16 · `d8f0a51` · all 80 cases and raw measurements](../evidence/packed-fixed-shared/README.md)

For one shared 64 KiB run, parsing and summing every value took
**2.93 µs** of CPU, down from 4.22 µs. Prost 0.14.4 took 22.05 µs.
Sharing removed 65,552 requested bytes per full read. A retained slice
can keep the caller's larger backing allocation alive.

All 80 combinations of input, size, split and operation cleared 1.5×
Prost in all 16 elapsed-time pairs. Only 20 requested fewer bytes than
the previous build. This comparison covers one fixed-width field.
The 140-case survey above measures a broader set of messages separately.

## gRPC with the same codec

[December 16 · `a1ee165` · plaintext](../evidence/grpc-endpoints-20261216/README.md#plaintext) · [TLS](../evidence/grpc-endpoints-20261216/README.md#tls) · [All 16 endpoint pairings and resource counts](../evidence/grpc-endpoints-20261216/README.md)

Both ends use Prost 0.14.4. Each pair below shows **pbrs-grpc / Tonic 0.14.6**
when replacing both endpoints together. These are medians of four runs,
with 1 KiB messages on one loopback connection and eight calls in flight.
Latency includes final status. A stream counts as one RPC.

| RPC | Successful RPC/s | p50 µs | p99 µs | Server CPU µs/RPC | Server allocations/RPC |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plain unary | 82,023 / 47,400 | 87 / 144 | 259 / 456 | 7.6 / 24.7 | 7.7 / 37.2 |
| Plain four replies | 39,075 / 43,048 | 159 / 166 | 828 / 470 | 28.1 / 28.4 | 17.2 / 45.2 |
| TLS unary | 61,512 / 32,849 | 107 / 201 | 389 / 721 | 10.4 / 31.1 | 11.4 / 42.6 |
| TLS four replies | 30,681 / 32,694 | 201 / 216 | 932 / 741 | 33.0 / 34.2 | 23.1 / 50.3 |

**Changing one endpoint.** With a Tonic server, switching clients gave
1.20× the unary throughput on plaintext. With a pbrs client, switching
servers gave 1.36× on unary and 0.80× on four replies. The pbrs server
had higher four-reply p99 for that client in all four plaintext and all
four TLS blocks. These ratios use the median of paired runs. In a
[separate plaintext run](../evidence/grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear),
p99 was already higher at the first decoded reply in 15/16 blocks.
The [server trace](../evidence/rx-10f/README.md) found a delay before
response headers. [Task profiles](../evidence/rx-10g/README.md) counted
fewer polls on the server and more on the client.
[HTTP/2 acceptance](../evidence/rx-10h/README.md) and
[waiting between polls](../evidence/rx-10i/README.md) both contributed.
With the full request already observed, 952 of 16,324 pbrs streams needed
a second poll before headers, compared with 0 of 16,275 on Tonic. Tracing
shifted the tail, so the table excludes those runs.
[Tracking Tokio’s budget](../evidence/rx-10j/README.md) traced the last
charge most often to write readiness. Skipping an empty receive failed
to improve eight-slot latency.
[Matching writes to HTTP/2 frames](../evidence/rx-10k/README.md) showed
that a larger buffer reduced socket calls but lost three of four throughput
pairs at eight slots. The server keeps the 4 KiB threshold.
[Two traces of first replies](../evidence/rx-10p/README.md) found
little overlap between slow calls and deferred older streams.
Tonic had the lower first-reply p99 in 20 of 24 untraced pairs at eight slots.
[Recording the deadline at admission](../evidence/sv-09f/README.md) reduced
server instructions 2.12–6.61% in six finite-timeout cases.
[Client waiter reuse](../evidence/cl-09k/README.md) saved 0.715% and was held back.

These instruction counts do not update the throughput results.
[Scheduled load](../evidence/grpc-endpoints-20261214/README.md#scheduled-load)
remains a separate, open qualification.

**Streaming and deadlines.** In [two server traces](../evidence/rx-10v/wake/README.md)
all 965 deferred wakes ran on the original worker. By the next poll
525 handlers had moved. Uninstrumented p99 varied enough to rule out
choosing a scheduler setting from those traces. Of 512 trailer-only
writes during slow waits, [404 followed matching DATA](../evidence/rx-10v/worker/README.md).
A [separate SX buffer trial](../evidence/sx-frame-growth/reserve/live/README.md)
raised saturated plaintext p99 in four of four pairs. Its patch stays out.

The [client load generator](../evidence/cl-09p/lag/README.md) missed
its handoff budget on over 91% of late admissions even with on-time
submission and all earlier offers received. These delays precede any RPC.
The [copied timeout](../evidence/sv-09g/README.md) and
[logging deadline](../evidence/sv-09h/README.md) fixes have separate
correctness checks. The endpoint table retains the last timed builds.

**Metadata costs.** [15 public API operations](../evidence/grpc-empty-metadata/README.md)
on the previous and updated pbrs runtime show empty clones falling from
21.55 to 2.52 ns of CPU and response construction from 15.03 to 9.59 ns.
Populated text lookups were flat. The endpoint table predates this change.

## Google wire kernel

[**57 parses and 57 deep clones**](../evidence/kernel-neighbor-copies/table.md) · [Longer controls](../evidence/kernel-neighbor-copies/longer.md) · [jemalloc](../evidence/kernel-neighbor-copies/allocator.md) · [Rebuild and verify](../evidence/kernel-neighbor-copies/README.md)

Google-generated Rust bindings vs direct C upb 35.1, December 16.
These are **CPU ns per operation**. Each parse creates and drops a fresh
message. Each write starts with a parsed message and a fresh output.
The ratio is the median of paired C / Rust CPU times. Above 1 favors Rust.
Rebuild the tables with `python3 -B docs/benchmarks/targets.py --kernel`.

| Packed input | Parse pbrs / C | Parse ratio | Write pbrs / C | Write ratio |
| --- | ---: | ---: | ---: | ---: |
| 256 fixed32 | 207 / 80 | 0.39× | 127 / 130 | 1.02× |
| 256 fixed64 | 211 / 96 | 0.45× | 160 / 159 | 1.00× |
| 256 booleans | 217 / 514 | 2.37× | 168 / 299 | 1.82× |
| Mixed, 256 per fixed field | 1,319 / 909 | 0.69× | 1,007 / 852 | 0.84× |
| 120 mixed-width int64s | 328 / 412 | 1.25× | 297 / 341 | 1.15× |
| 11 int64s, negative first | 145 / 74 | 0.51× | 56 / 60 | 1.08× |
| 2 wide int64s | 119 / 51 | 0.43× | 40 / 56 | 1.39× |
| 1 small and 2 wide int64s | 125 / 54 | 0.43× | 43 / 58 | 1.36× |
| Mixed, one per fixed field | 464 / 149 | 0.32× | 172 / 132 | 0.77× |

[Parse and clone · `627a9bd`](../evidence/kernel-neighbor-copies/README.md)
use two clean builds and 48 pairs per input on glibc. The target counts
also include [longer controls](../evidence/kernel-neighbor-copies/longer.md)
and [13 clone inputs on jemalloc](../evidence/kernel-neighbor-copies/allocator.md)
where available. One empty input appears twice as a control.
[Earlier measurements](../evidence/kernel-short-payloads/README.md) remain separate.

[Write · `962a30f`](../evidence/kernel-packed-writes/int64-size/README.md)
uses the main run for medians. The 120-ID writer went from seven
allocation requests to one. C led in 47 of 48 mixed-message pairs.
Including the [clean replay](../evidence/kernel-packed-writes/int64-size/README.md#clean-replay),
booleans reached 1.5× C upb in 46 of 48 pairs. All nine write cases
still have at least one pair below target.

[Size queries · `962a30f`](../evidence/kernel-packed-writes/int64-size/README.md#size-without-writing)
took **131 ns for 120 int64s**, down from 204 ns at `b4c4ea1`. That
1.545× paired improvement compares two Rust revisions. The C upb rows
above time actual writes.
[Six fixed64 loops](../evidence/kernel-fixed-storage/fixed64/README.md)
each lost all 12 pairs against the current loop.

**Replacing one value.** [Indexed set · `6c5f9b2`](../evidence/kernel-indexed-set/README.md)
cut the CPU cost of changing the first of 256 fixed64 values from
101.25 to 3.55 ns. C upb took 3.17 ns through its generic setter and
1.63 ns through a checked typed pointer. The target table uses the
typed path across all 13 lengths and positions.

**Editing in a loop.** [Mutable views · `941864b`](../evidence/kernel-indexed-set/held/README.md)
compared 256 fixed64 values with checked typed C upb. Reusing the mutable
view cut cyclic edits from 4.20 to 2.00 ns versus the earlier Rust build.
Reopening the field took 3.24 ns. C led on both paths at 1.39 and 1.73 ns.
The target table counts 24 pairs per case from each of two local builds.

**Packed int64s.** [`a1d77f9` vs `1179b66`](../evidence/kernel-packed-decode/short-tail/README.md)
cut requests from 13 to 7 for 256 one-byte values. The table uses 24
pairs per shape. The coverage row includes the four shapes repeated
in the general run. None of 672 pairs reached 2×. The 64-value
ratio rounds to 1.00× from 0.9951×.

**Repeated values.** Parsing 1,024 draws from 32 labels needed
90 allocation requests. Rust reached 1.5× C upb in
47 of 48 pairs. With every label distinct, C still led.
Earlier Rust is `11a7f18` except for the first three rows from the
[packed int64 study](../evidence/kernel-packed-decode/short-tail/README.md).

| Fresh parse and drop | Earlier Rust ns | pbrs ns | C upb ns | C / pbrs CPU |
| --- | ---: | ---: | ---: | ---: |
| 16 one-byte int64s | 182 | 146 | 81 | 0.55× |
| 64 one-byte int64s | 259 | 201 | 199 | 1.00× |
| 256 one-byte int64s | 501 | 474 | 683 | 1.42× |
| 1 empty byte string | 107 | 108 | 44 | 0.40× |
| 16 empty byte strings | 120 | 118 | 201 | 1.71× |
| 1,024 empty byte strings | 519 | 520 | 9,775 | 18.74× |
| 32 × 8 B, 26 distinct | 766 | 762 | 394 | 0.51× |
| 256 × 8 B, 26 distinct | 2,183 | 2,179 | 2,702 | 1.22× |
| 1,024 × 8 B, 26 distinct | 4,900 | 4,890 | 10,115 | 2.07× |
| 8 × 12 B strings | 298 | 295 | 175 | 0.58× |
| 1,024 × 8 B, all distinct | 21,789 | 21,937 | 10,017 | 0.46× |
| 1,024 × 8 B, draws from 16 labels | 4,842 | 4,887 | 10,069 | 2.07× |
| 1,024 × 8 B, draws from 32 labels | 5,046 | 5,080 | 10,089 | 2.00× |
| 1,024 values, every eighth empty | 20,117 | 20,054 | 10,156 | 0.51× |
| 1,024 strings, 16 distinct | 5,215 | 5,252 | 19,726 | 3.78× |

**Deep clone.** For [512 adjacent pairs](../evidence/kernel-neighbor-copies/README.md),
median CPU dropped from 19.04 to 17.49 µs. C upb took 6.54 µs.
With 32 labels Rust reached 1.58× C at the median and cleared 1.5×
on 43/48 pairs. [Allocator profiles](../evidence/kernel-distinct-owners/README.md)
explain why distinct values still cost more to copy.

| Deep clone and drop | Earlier Rust ns | pbrs ns | C upb ns | C / pbrs CPU |
| --- | ---: | ---: | ---: | ---: |
| 1 fixed32 | 97 | 98 | 39 | 0.40× |
| 256 fixed32 | 180 | 179 | 646 | 3.60× |
| 256 fixed64 | 176 | 177 | 935 | 5.28× |
| 256 booleans | 184 | 184 | 596 | 3.27× |
| Mixed, 256 per fixed field | 1,165 | 1,158 | 5,479 | 4.71× |
| 1 empty byte string | 98 | 94 | 35 | 0.37× |
| 1 × 8 B | 130 | 129 | 35 | 0.28× |
| 1,024 empty byte strings | 904 | 898 | 6,218 | 6.87× |
| 256 × 8 B, 26 distinct | 2,486 | 2,423 | 1,750 | 0.72× |
| 1,024 × 8 B, 26 distinct | 3,251 | 3,259 | 6,613 | 2.02× |
| 256 × 8 B, all distinct | 7,033 | 6,998 | 1,719 | 0.25× |
| 1,024 × 8 B, all distinct | 27,351 | 27,408 | 6,572 | 0.24× |
| 1,024 × 8 B, draws from 16 labels | 3,278 | 3,295 | 6,669 | 2.02× |
| 1,024 × 8 B, draws from 32 labels | 4,058 | 4,065 | 6,523 | 1.58× |
| 1,024 × 8 B, 512 adjacent pairs | 19,036 | 17,491 | 6,538 | 0.37× |
| 1,024 values, every eighth empty | 24,443 | 24,374 | 6,857 | 0.28× |
| 1,024 strings, 16 distinct | 3,281 | 3,270 | 6,570 | 2.00× |

[Field access](../scoreboard.md#wire-kernel) has separate costs.

## Reflection

[December 16 · `d42169f` · complete reads and parser controls](../evidence/reflection-json-keys/README.md)

Each cell shows **pbrs / prost-reflect 0.16.5** for a fresh dynamic
message with a warm descriptor pool. The [borrowed-name trial](../evidence/reflection-json-keys/README.md#rechecks) regressed an escaped key. These numbers use the retained reader.
A [later lookup trial](../evidence/reflection-json-misses/README.md)
also slowed that field. Its timings stay separate.

| JSON input | p50 ns | p99 ns | Allocations |
| --- | ---: | ---: | ---: |
| Known integer | 215 / 170 | 315 / 186 | 4 / 2 |
| Known child | 371 / 301 | 446 / 332 | 7 / 4 |
| 16 ignored integers | 2,729 / 1,242 | 3,335 / 1,357 | 39 / 18 |
| Same input with escaped names | 2,850 / 1,512 | 4,242 / 2,213 | 41 / 20 |

<a id="changes-since-the-endpoint-benchmarks"></a>
## Setup costs

| Change | Before → after | Scope |
| --- | ---: | --- |
| [Unary call future](../evidence/cl-09i/README.md) | 5,176 bytes | Held a smaller variant after a repeatable TLS loss |
| [Minimal grpc-go reply](../evidence/cl-09h/README.md) | 10 → 3 plaintext, 13 → 6 TLS | Client allocations per unary RPC with one call in flight |
| [Standard request headers](../evidence/cl-09e/README.md) | 13.43 → 12.03 client allocations/RPC | Eight concurrent unary calls to a Tonic server |
| [Client buffer](../evidence/cl-09a/README.md) | 4,608 → 1,152 B | Initial buffer on uploads and bidirectional calls |
| [Deadline header](../evidence/cl-09b/README.md) | 10 → 9 allocations | Client side of a fresh unary call, 5 s timeout |
| [Closed upload](../evidence/cl-09c/README.md) | 2 fewer allocations, 864 B saved | Client with 16 queued messages |
| [Server handoff](../evidence/sv-09a/README.md) | 9 → 8 allocations | Opening a bidirectional RPC |
| [Server stack](../evidence/sv-09b/README.md) | 11,016 → 4,088 B | Compiled bidirectional poll frame on x86-64 |

The [client profiles](../evidence/cl-09e/README.md) measured 2.1–5.8%
fewer instructions with header reuse. A [longer unary comparison](../evidence/cl-09f/README.md)
against one Tonic server found **1.34× plaintext and 1.25× TLS throughput**
for the pbrs client vs Tonic. These are medians of paired ratios over
12 blocks per transport. The change in elapsed time from header reuse
alone varied. Upload buffering needs separate tests.

## SX workloads

**34 of 50 workloads have local Rust comparisons.** These December 15–16, 2026 runs used a shared host and [reconstructed inputs](../evidence/sx-codec/README.md#reproduce-and-interpret). [All 50](../gap-audit.md#sx-benchmark-coverage) still need same-host comparisons with the full peer set, including native SX.
Ratios above 1 favor pbrs. The ten standard codec rows divide median Prost
time by median pbrs time. Full reads and RPCs use the median of paired
ratios. For RPCs we divide pbrs throughput by peer throughput in each
repeat. Ranges span paired repeats.

### Protobuf vs. Prost 0.14.6

pbrs at [`853f2df`](../evidence/sx-child-windows/README.md#standard-sx-results) led on **10/10 operations** and **60/60 pairs**. Times show pbrs / Prost in ns per operation. Each order ran three times. Six operations reached 1.5× in every repeat. Only Numbers cleared 3× by median in both orders. Overall, 42/60 pairs reached 1.5× and 17/60 reached 3×.

| Operation | [pbrs first](../evidence/sx-child-windows/standard/pbrs-first.jsonl) | Ratio | [Prost first](../evidence/sx-child-windows/standard/prost-first.jsonl) | Ratio | Six-pair range |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small decode | 42.03 / 77.16 | 1.836× | 42.46 / 75.87 | 1.787× | 1.697–1.851× |
| Small encode | 13.57 / 23.47 | 1.730× | 13.88 / 23.51 | 1.694× | 1.656–1.752× |
| Nested decode | 612.04 / 720.70 | 1.178× | 616.23 / 723.18 | 1.174× | 1.123–1.211× |
| Nested encode | 148.15 / 349.30 | 2.358× | 149.39 / 342.71 | 2.294× | 2.269–2.369× |
| Numbers decode | 325.60 / 3,015.66 | 9.262× | 331.93 / 3,023.28 | 9.108× | 8.967–9.378× |
| Numbers encode | 53.53 / 3,926.44 | 73.350× | 53.80 / 3,945.28 | 73.332× | 69.766–75.076× |
| Strings decode | 3,064.02 / 4,753.47 | 1.551× | 3,155.71 / 4,695.58 | 1.488× | 1.484–1.563× |
| Strings encode | 536.11 / 774.63 | 1.445× | 533.30 / 769.66 | 1.443× | 1.432–1.513× |
| Large decode | 215,329.79 / 253,574.33 | 1.178× | 222,938.20 / 246,298.03 | 1.105× | 1.088–1.345× |
| Large encode | 25,606.13 / 78,675.13 | 3.073× | 26,164.66 / 77,031.45 | 2.944× | 2.879–3.150× |

Decode parses and drops the message. Encode reuses a buffer and an unchanged message. Numbers can forward packed bytes without reading each value.

**Editing SX Large.** The [first write after an append](../evidence/sx-packed-mutation/README.md)
took 5.19% less median elapsed time for slice input and 4.91% less for
shared input than at `48b547a`. On paired CPU the isolated write reached
1.416× and 1.419× Prost 0.14.6. Including clone, append and drop, it
reached 0.982× and 0.969×. This operation is separate from standard SX.

A [packed ID cache experiment](../evidence/sx-packed-write-traffic/README.md)
cut first-write allocation requests from 1,014 to 72. Cached writes used
5.33–6.82% more instructions, so the library keeps the existing cache.

### Reading every SX field

[Regenerated bindings at `f85ece5`](../evidence/sx-inline-strings/README.md) took 671 ns to parse and read a shared Nested message, down from 861.5 ns.

Each of the [six driver orders](../evidence/sx-inline-strings/times.jsonl) measured
4,001 reads of Nested and 1,001 of Large on one host. The table shows median
p50s and median paired ratios. These reads count separately from the ten
standard SX operations. Neither sample size meets the p99 threshold.

| Parse and read | pbrs | Prost 0.14.6 | Ratio |
| --- | ---: | ---: | ---: |
| Nested · shared input | 671 ns | 691 ns | 1.03× |
| Nested · slice | 656 ns | 641 ns | 0.98× |
| Large · shared input | 286.4 µs | 275.5 µs | 0.96× |
| Large · slice | 289.5 µs | 285.7 µs | 0.99× |

Rebuild the table with `python3 -B docs/benchmarks/targets.py --sx-reads`.

### gRPC server vs. Tonic 0.14.9

pbrs-grpc at [`3f13d5a`](../evidence/sx-server/README.md#one-server-core) led on **7/8 one-core medians**. Tonic ran first. The load generator used three CPUs. The eight four-core cases remain unmeasured.
Each unary RPC or stream exchange sends 54 bytes each way. Rates are
the median exchanges per second for each implementation. p99 shows
pbrs / Tonic at those rates. The paired median divides rates within
each repeat first. Wins count faster repeats against Tonic.

With 128 TLS unary calls in flight, dividing the two median rates gives
2.26×. The **paired median is 1.58×**, with one repeat at 1.44×.
Three of eight cases reached 1.5× throughput in every repeat. None reached
2× throughput or held p99 to two thirds of Tonic’s or less in every repeat.

| [Server workload](../evidence/sx-server/one-core.jsonl) | pbrs/s | Tonic/s | Paired median | Paired range | Wins | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 · unary | 25,400 | 22,375 | 1.211× | 1.120–1.429× | 3/3 | 135.0 / 87.9 |
| h2c · 1 · stream | 31,925 | 30,041 | 1.025× | 0.995–1.106× | 2/3 | 67.3 / 106.2 |
| h2c · 128 · unary | 104,397 | 63,999 | 1.542× | 1.514–2.496× | 3/3 | 5,697.5 / 6,709.2 |
| h2c · 128 · stream | 295,636 | 156,541 | 2.066× | 1.788–2.589× | 3/3 | 3,147.8 / 3,383.3 |
| TLS · 1 · unary | 21,612 | 15,816 | 1.366× | 0.994–1.665× | 2/3 | 105.3 / 301.1 |
| TLS · 1 · stream | 23,233 | 24,084 | 0.965× | 0.760–1.005× | 1/3 | 211.3 / 167.6 |
| TLS · 128 · unary | 90,846 | 40,166 | 1.576× | 1.440–2.262× | 3/3 | 3,762.2 / 8,609.8 |
| TLS · 128 · stream | 364,776 | 140,685 | 2.663× | 1.715–3.386× | 3/3 | 1,445.9 / 3,369.0 |

### gRPC client vs. Tonic 0.14.9

pbrs-grpc at [`c360bdf`](../evidence/sx-client/README.md#one-cpu-per-side) led Tonic in **7/8 paired medians** and preframed raw h2 in **3/8**. Each client used one CPU against a one-core Tonic server. The eight cases against gRPC C++ callback remain unmeasured.

At 128 in flight the Tonic server used **89.2–97.8%** of its CPU across
36 timed runs. The [per-case report](running.md#find-the-largest-gaps)
tracks client CPU per exchange separately. pbrs used less than raw h2 in
6/24 pairs across both loads. Raw h2 sends prebuilt frames.

The historical reports for [Tonic](../evidence/sx-client/README.md) and
[grpc-go](../evidence/sx-client-go/README.md) compared median rates separately.
That gave pbrs 2/8 and 4/8 wins against raw h2. Pairing each repeat gives
3/8 on each server. No client case reached 1.5× throughput in every repeat.

| [Client workload](../evidence/sx-client/one-core.jsonl) | pbrs/s | Tonic/s | Raw h2/s | Paired median vs. Tonic | Paired range | Wins | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 · unary | 16,142 | 9,997 | 17,552 | 1.453× | 1.451–1.615× | 3/3 | 342.78 / 530.94 |
| h2c · 1 · stream | 24,027 | 28,622 | 29,960 | 0.839× | 0.625–0.915× | 0/3 | 190.85 / 92.35 |
| h2c · 128 · unary | 68,572 | 65,716 | 73,019 | 1.043× | 0.706–1.144× | 2/3 | 3,962.88 / 5,541.89 |
| h2c · 128 · stream | 203,199 | 182,847 | 198,335 | 1.122× | 0.960–1.125× | 2/3 | 1,452.03 / 2,363.39 |
| TLS · 1 · unary | 15,817 | 12,466 | 17,433 | 1.377× | 1.269–1.396× | 3/3 | 189.06 / 174.97 |
| TLS · 1 · stream | 27,364 | 26,732 | 27,937 | 1.020× | 0.901–1.024× | 2/3 | 73.66 / 106.37 |
| TLS · 128 · unary | 62,862 | 60,708 | 65,046 | 1.099× | 1.018–1.274× | 3/3 | 3,713.02 / 3,983.36 |
| TLS · 128 · stream | 178,242 | 166,078 | 172,314 | 1.070× | 1.015–1.287× | 3/3 | 1,286.14 / 1,673.21 |

In a [separate six-pair check](../evidence/sx-client-stream/README.md#six-timing-pairs) of one plaintext stream, each client won three times. Tonic retained the higher median.

#### Unary client update

[`af77c38` against grpc-go 1.85.0](../evidence/cl-09i/README.md) led
Tonic 0.14.9 in **16/16 throughput pairs**. Each client used one core.
The fixed server used **58.1–75.6%** of its three-core budget at
128 in flight. pbrs used **33–50% less client CPU per call**
on the paired medians. Throughput reached 1.11–1.42× Tonic. One of 16 pairs reached 1.5×.
[Two smaller call futures](../evidence/cl-09i/split/README.md) each won
2/4 TLS throughput pairs against the original client. Both remain experiments.

The label gives transport and calls in flight. Cost columns show
**pbrs / Tonic**. Rates are medians. Paired rate is the median of four
pbrs-to-Tonic ratios. Allocations come from two separate pairs.

| [SX unary](../evidence/cl-09i/current/rows.jsonl) | pbrs/s | Tonic/s | Paired rate | Wins | p99 µs | CPU µs/RPC | Allocations/RPC |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 | 15,684 | 13,775 | 1.113× | 4/4 | 175.68 / 177.09 | 20.45 / 29.63 | 3.00 / 36.00 |
| h2c · 128 | 145,177 | 97,392 | 1.423× | 4/4 | 4,011.01 / 3,985.41 | 4.22 / 8.82 | 9.51 / 36.02 |
| TLS · 1 | 15,370 | 11,727 | 1.319× | 4/4 | 175.55 / 196.48 | 21.82 / 32.88 | 6.56 / 40.29 |
| TLS · 128 | 128,705 | 95,249 | 1.358× | 4/4 | 4,093.95 / 4,215.81 | 4.76 / 8.76 | 10.09 / 36.72 |

These are generated client stacks using pbrs and Prost 0.14.6 respectively.
The p99 values are at each client's achieved rate. At 128 in flight over
plaintext, the median p99 for pbrs was 4,011 µs vs 3,985 µs for Tonic.

[A separate experiment](../evidence/cl-09i/README.md#what-changed-on-the-wire)
saved 1,296 bytes per call but lost seven of eight throughput pairs against
`af77c38` with one TLS call in flight. A [four-way control](../evidence/cl-09i/README.md#does-the-tls-loss-also-affect-tonic)
found 11.2% lower paired throughput for pbrs and a 0.2% increase for
Tonic in the same binaries. The patch remains out of main.

**Earlier run with one core for grpc-go.**

[`071d571` against grpc-go 1.85.0](../evidence/cl-09h/README.md) used
**39–49% less client CPU per call** than Tonic 0.14.9 across four
workloads. Tonic led plaintext throughput at 128 in flight. With pbrs
at that load, the server used 97–98% of its CPU.

| [SX unary](../evidence/cl-09h/tonic/rows.jsonl) | pbrs/s | Tonic/s | Paired rate | Wins | p99 µs | CPU µs/RPC | Allocations/RPC |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 | 14,734 | 12,209 | 1.174× | 3/4 | 206.66 / 206.21 | 22.57 / 37.26 | 3.00 / 36.00 |
| h2c · 128 | 64,625 | 64,949 | 0.995× | 1/4 | 4,507.65 / 4,911.10 | 5.93 / 10.00 | 9.65 / 36.02 |
| TLS · 1 | 13,600 | 10,566 | 1.266× | 4/4 | 192.06 / 237.38 | 25.41 / 43.04 | 6.00 / 40.00 |
| TLS · 128 | 64,917 | 55,838 | 1.182× | 4/4 | 4,855.81 / 4,986.88 | 5.84 / 11.69 | 10.04 / 36.54 |

These generated clients include their own codecs. All 16 pairs were
below 1.5× Tonic’s throughput. The older run below also includes streaming and
raw h2. Each run uses its own matched peers.

#### grpc-go server

With [grpc-go 1.85.0](../evidence/sx-client-go/README.md) on one CPU and
one CPU per client, [`d4465f7`](../evidence/sx-client-go/reproduce.md)
led Tonic in **7/8 paired medians** and **15/24 pairs**. It led the raw h2
driver in 3/8 paired medians. Every workload had at least one Tonic win.
On one plaintext stream, the ratio of medians was 1.017× but the
[median of three paired ratios](../evidence/sx-client-go/README.md) was 0.993×.

At 128 in flight grpc-go used **93.0–99.8%** of its CPU across 36 timed
runs. pbrs used less client CPU per exchange than raw h2 in 7/24 pairs
across both loads. The Tonic and grpc-go runs used different client
revisions. Compare drivers within each table.

| [Client workload](../evidence/sx-client-go/one-core.jsonl) | pbrs/s | Tonic/s | Raw h2/s | Paired median vs. Tonic | Paired range | Wins | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 · unary | 15,883 | 13,389 | 17,650 | 1.057× | 0.951–1.186× | 2/3 | 237.18 / 256.77 |
| h2c · 1 · stream | 26,520 | 26,070 | 25,640 | 0.993× | 0.957–1.023× | 1/3 | 114.05 / 120.13 |
| h2c · 128 · unary | 70,680 | 66,471 | 72,948 | 1.059× | 0.909–1.340× | 2/3 | 4,182.02 / 4,591.61 |
| h2c · 128 · stream | 294,148 | 271,381 | 288,307 | 1.084× | 0.987–1.118× | 2/3 | 1,799.17 / 2,015.23 |
| TLS · 1 · unary | 14,189 | 12,957 | 15,874 | 1.008× | 0.991–1.203× | 2/3 | 206.85 / 215.81 |
| TLS · 1 · stream | 24,554 | 23,885 | 24,254 | 1.023× | 0.899–1.078× | 2/3 | 107.58 / 125.69 |
| TLS · 128 · unary | 67,894 | 66,953 | 70,890 | 1.013× | 0.984–1.104× | 2/3 | 3,948.54 / 4,485.12 |
| TLS · 128 · stream | 303,368 | 276,543 | 287,901 | 1.061× | 0.975–1.119× | 2/3 | 1,768.45 / 1,897.47 |

[Run the comparisons](../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-clients) · [Replay both tables](running.md#find-the-largest-gaps).
