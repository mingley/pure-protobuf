# Performance at a glance

**December 16, 2026** · [Reproduce](running.md) · [SX commands](../../bench/sx/README.md) · [All studies](../benchmarks.md) · [Open gaps](../gap-audit.md)

| What you run | pbrs | Comparison | Result |
| --- | ---: | ---: | --- |
| [Generated Rust · 140 comparisons](#generated-rust) | **70 wins** | 60 Prost wins | 10 varied across runs |
| [SX codec · 10 operations](#sx-workloads) | **10 wins** | 0 Prost wins | pbrs in both driver orders |
| [gRPC client · unary against Tonic](#grpc-with-the-same-codec) | **44,151/s** | 34,222/s Tonic | pbrs-grpc |
| [gRPC server · unary with a pbrs client](#grpc-with-the-same-codec) | **57,691/s** | 44,151/s Tonic | pbrs-grpc |
| [gRPC server · four replies with a pbrs client](#grpc-with-the-same-codec) | 40,674/s | **40,792/s** Tonic | Tonic |
| [gRPC over TLS · four replies, both ends](#grpc-with-the-same-codec) | 909 µs p99 | **717 µs** p99 Tonic | Tonic |
| [SX server · one core](#grpc-server-vs-tonic-0149) | **7 wins** | 1 Tonic win | pbrs-grpc on all saturated cases |
| [SX client · one core](#grpc-client-vs-tonic-0149) | **7 wins** | 1 Tonic win | Raw h2 also beat pbrs on 6 of 8 |
| [Google wire kernel · packed writes](#google-wire-kernel) | 1 win | **3 C upb wins** | pbrs led on booleans |
| [Reflection · 16 ignored fields, p50](#reflection) | 2,729 ns | **1,242 ns** prost-reflect | prost-reflect |

Each row links to the last measured revision for that workload. These are
local measurements on different builds. Compare within a row. The non-SX gRPC
rates use plaintext and eight calls in flight. Higher
rates and lower times are better. No workload has completed the
[multi-host qualification](../benchmark-contract.md).

## Generated Rust

[December 14 · `754d694` · all 28 messages and 140 timings](../evidence/readme-20261214/README.md#all-28-message-fixtures) · [Reproduction](../evidence/readme-20261214/README.md#reproduce-the-comparison)

A win means the same library was faster in all three processes. The last
column counts pbrs wins by at least 3× in **each** process.

| Operation | pbrs wins | Prost 0.14.4 wins | Mixed | ≥3× |
| --- | ---: | ---: | ---: | ---: |
| First encode after parsing | 18 | 8 | 2 | 3 |
| Repeated encode | 16 | 8 | 4 | 1 |
| Owned decode | 17 | 10 | 1 | 1 |
| Decode and read all fields | 15 | 11 | 2 | 1 |
| Build from scratch | 4 | 23 | 1 | 1 |
| **Total** | **70** | **60** | **10** | **7** |

For [256 packed IDs](../evidence/readme-20261214/README.md#protobuf-with-owned-output),
the first encode took **76 vs 969 ns**, decode and sum took **248 vs
767 ns**, and building from scratch took **100 vs 57 ns**. pbrs can
reuse packed data after parsing. A fresh build cannot.

## gRPC with the same codec

[December 14 · `240cf1a` · plaintext](../evidence/grpc-endpoints-20261214/README.md#plaintext) · [TLS](../evidence/grpc-endpoints-20261214/README.md#tls) · [All 16 endpoint combinations and resource counts](../evidence/grpc-endpoints-20261214/README.md)

Both ends use Prost. The table compares two pbrs-grpc endpoints with
two Tonic 0.14.6 endpoints. Each pair shows **pbrs / Tonic**. These
are medians of four runs, with 1 KiB messages on one loopback
connection, eight calls in flight. Latency includes final status.

| RPC | Successful RPC/s | p50 µs | p99 µs | Server CPU µs/RPC | Server allocations/RPC |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plain unary | 57,691 / 34,222 | 133 / 210 | 320 / 508 | 7.9 / 37.8 | 7.7 / 37.2 |
| Plain four replies | 40,674 / 32,536 | 174 / 230 | 580 / 576 | 25.3 / 37.8 | 16.9 / 45.2 |
| TLS unary | 45,723 / 31,685 | 159 / 239 | 345 / 519 | 10.7 / 33.3 | 11.2 / 42.5 |
| TLS four replies | 29,676 / 25,339 | 232 / 282 | 909 / 717 | 39.1 / 44.9 | 23.2 / 50.7 |

**Changing one endpoint.** With a Tonic server, switching clients gave
1.25× the unary throughput. With a pbrs client, switching servers gave
1.51× on unary and 0.91× on four replies. These plaintext ratios are
medians of paired runs, so they can differ from dividing the rates above.
[Scheduled load](../evidence/grpc-endpoints-20261214/README.md#scheduled-load)
did not establish equal-rate latency.

## Google wire kernel

[December 16 · `d42169f` · raw results](../evidence/kernel-fixed-storage/base-peer.jsonl) · [Build and replay](../evidence/kernel-fixed-storage/README.md)

Google-generated Rust bindings and direct C upb 35.1 re-encoded the
same parsed messages. These are median CPU nanoseconds per write in
12 paired runs. The last column counts pairs with lower CPU for Rust.

| Packed message | pbrs ns | C upb ns | Rust wins |
| --- | ---: | ---: | ---: |
| 256 fixed32 | 320 | **143** | 0/12 |
| 256 fixed64 | 427 | **169** | 0/12 |
| 256 booleans | **205** | 247 | 11/12 |
| Mixed | 2,180 | **774** | 0/12 |

The [four-value writer experiment](../evidence/kernel-fixed-storage/README.md#why-hold-it)
lost time on dense size queries. The table above uses the retained writer.
[Decode, clone and field access](../scoreboard.md) have separate studies.

## Reflection

[December 16 · `d42169f` · complete reads and parser controls](../evidence/reflection-json-keys/README.md)

Each cell shows **pbrs / prost-reflect 0.16.5** for a fresh dynamic
message with a warm descriptor pool. The [borrowed-name trial](../evidence/reflection-json-keys/README.md#rechecks) regressed an escaped key. These numbers use the retained reader.

| JSON input | p50 ns | p99 ns | Allocations |
| --- | ---: | ---: | ---: |
| Known integer | 215 / 170 | 315 / 186 | 4 / 2 |
| Known child | 371 / 301 | 446 / 332 | 7 / 4 |
| 16 ignored integers | 2,729 / 1,242 | 3,335 / 1,357 | 39 / 18 |
| Same input with escaped names | 2,850 / 1,512 | 4,242 / 2,213 | 41 / 20 |

## Changes since the endpoint benchmarks

| Change | Before → after | Scope |
| --- | ---: | --- |
| [Client buffer](../evidence/cl-09a/README.md) | 4,608 → 1,152 B | Initial buffer on uploads and bidirectional calls |
| [Deadline header](../evidence/cl-09b/README.md) | 10 → 9 allocations | Client side of a fresh unary call, 5 s timeout |
| [Server handoff](../evidence/sv-09a/README.md) | 9 → 8 allocations | Opening a bidirectional RPC |
| [Server stack](../evidence/sv-09b/README.md) | 11,016 → 4,088 B | Compiled bidirectional poll frame on x86-64 |

These checks measure specific costs. A new same-host endpoint comparison
is needed to establish the effect on throughput and tail latency.

## SX workloads

**26 of 50 workloads have local Rust comparisons.** These December 15–16, 2026 runs used a shared host and [reconstructed inputs](../evidence/sx-codec/README.md#reproduce-and-interpret). [All 50](../gap-audit.md#sx-benchmark-coverage) still need same-host comparisons with the full peer set, including native SX.
Ratios above 1 favor pbrs. We divide Prost time by pbrs time for codecs and pbrs throughput by Tonic throughput for gRPC. Ratios compare medians. Ranges span paired repeats.

### Protobuf vs. Prost 0.14.6

pbrs at [`853f2df`](../evidence/sx-child-windows/README.md#standard-sx-results) led on **10/10 operations** and **60/60 pairs**. Times show pbrs / Prost in ns per operation. Each order ran three times. Only Numbers cleared 3× by median in both orders. Overall, 17/60 pairs reached 3×.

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

Decode parses and drops the message. Encode reuses a buffer and an unchanged message. Numbers can forward packed bytes without reading each value. [Full reads](../evidence/sx-child-windows/README.md#generated-api-results) can favor Prost.

### gRPC server vs. Tonic 0.14.9

pbrs-grpc at [`3f13d5a`](../evidence/sx-server/README.md#one-server-core) led on **7/8 one-core medians**. Tonic ran first. The load generator used three CPUs. The eight four-core cases remain unmeasured.
Both gRPC tables count unary RPCs or message pairs on open streams per second. Each exchange uses a 54-byte protobuf payload in each direction, with 1 or 128 exchanges in flight. p99 shows pbrs / Tonic at each median rate. Wins count faster repeats against Tonic.

| [Server workload](../evidence/sx-server/one-core.jsonl) | pbrs/s | Tonic/s | Ratio | Paired range | Wins | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 · unary | 25,400 | 22,375 | 1.14× | 1.12–1.43× | 3/3 | 135.0 / 87.9 |
| h2c · 1 · stream | 31,925 | 30,041 | 1.06× | 0.99–1.11× | 2/3 | 67.3 / 106.2 |
| h2c · 128 · unary | 104,397 | 63,999 | 1.63× | 1.51–2.50× | 3/3 | 5,697.5 / 6,709.2 |
| h2c · 128 · stream | 295,636 | 156,541 | 1.89× | 1.79–2.59× | 3/3 | 3,147.8 / 3,383.3 |
| TLS · 1 · unary | 21,612 | 15,816 | 1.37× | 0.99–1.66× | 2/3 | 105.3 / 301.1 |
| TLS · 1 · stream | 23,233 | 24,084 | 0.96× | 0.76–1.01× | 1/3 | 211.3 / 167.6 |
| TLS · 128 · unary | 90,846 | 40,166 | 2.26× | 1.44–2.26× | 3/3 | 3,762.2 / 8,609.8 |
| TLS · 128 · stream | 364,776 | 140,685 | 2.59× | 1.72–3.39× | 3/3 | 1,445.9 / 3,369.0 |

### gRPC client vs. Tonic 0.14.9

pbrs-grpc at [`c360bdf`](../evidence/sx-client/README.md#one-cpu-per-side) led Tonic on **7/8 medians** and preframed raw h2 on **2/8**. Each client used one CPU against a one-core Tonic server. The 16 cases against gRPC C++ callback and grpc-go remain unmeasured.

| [Client workload](../evidence/sx-client/one-core.jsonl) | pbrs/s | Tonic/s | Raw h2/s | Ratio vs. Tonic | Paired range | Wins | p99 µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h2c · 1 · unary | 16,142 | 9,997 | 17,552 | 1.615× | 1.451–1.615× | 3/3 | 342.78 / 530.94 |
| h2c · 1 · stream | 24,027 | 28,622 | 29,960 | 0.839× | 0.625–0.915× | 0/3 | 190.85 / 92.35 |
| h2c · 128 · unary | 68,572 | 65,716 | 73,019 | 1.043× | 0.706–1.144× | 2/3 | 3,962.88 / 5,541.89 |
| h2c · 128 · stream | 203,199 | 182,847 | 198,335 | 1.111× | 0.960–1.125× | 2/3 | 1,452.03 / 2,363.39 |
| TLS · 1 · unary | 15,817 | 12,466 | 17,433 | 1.269× | 1.269–1.396× | 3/3 | 189.06 / 174.97 |
| TLS · 1 · stream | 27,364 | 26,732 | 27,937 | 1.024× | 0.901–1.024× | 2/3 | 73.66 / 106.37 |
| TLS · 128 · unary | 62,862 | 60,708 | 65,046 | 1.035× | 1.018–1.274× | 3/3 | 3,713.02 / 3,983.36 |
| TLS · 128 · stream | 178,242 | 166,078 | 172,314 | 1.073× | 1.015–1.287× | 3/3 | 1,286.14 / 1,673.21 |

In a [separate six-pair check](../evidence/sx-client-stream/README.md#six-timing-pairs) of one plaintext stream, each client won three times. Tonic retained the higher median. [Run the comparisons](../../bench/sx/README.md).
