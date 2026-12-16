# Rust gRPC clients on SX workloads against grpc-go

**December 16, 2026 · one CPU per side · local reconstruction** ·
[Source `d4465f7`](https://github.com/mingley/pure-protobuf/commit/d4465f741da3aa18d80d0d60659437424d550126) · [Samples](one-core.jsonl) · [Inputs and build](reproduce.md) · [Both fixed servers](../../benchmarks/README.md#grpc-client-vs-tonic-0149)

pbrs-grpc had higher median throughput than Tonic 0.14.9 on all eight
inputs. **No lead held across all three repeats.** pbrs led in 15 of 24
paired runs and had lower p99 in 15 of 24. None reached 2× throughput.
Median leads ranged from 1.4% for concurrent TLS unary to 18.6% for
one plaintext unary call in flight.

One plaintext stream illustrates why the order matters. pbrs led
26,520 to 26,070 exchanges/s at the two median rates. Dividing the
rates **within each repeat** gives 1.023×, 0.993× and 0.957×. The
preframed raw h2 generator led both clients on all four unary medians.
pbrs led raw h2 on the four stream medians and in 10/24 pairs overall.

## What the server can tell us

The server used 94.8–99.6% of its CPU in all 12 median-rate samples at
128 in flight. A faster client can wait for the server. Recheck those
workloads with more server capacity before attributing a limit to either
client. Run the fixed one-core workload separately for SX comparability.
A matched-rate latency comparison and a common p99 and error budget
for throughput are still needed.

The [generated clients](../../../bench/sx/client/src/driver.rs) use
different message codecs. Each clones, encodes, decodes and checks the
reply, including final status. The raw generator sends a prebuilt
frame. Compare these as complete client paths. The
[same-codec experiment](../../benchmarks/README.md#grpc-with-the-same-codec)
isolates the transport on a different workload.

## Client rates and costs

Each exchange is one unary RPC or one message pair on an open stream.
The 54-byte protobuf payload takes 59 bytes with gRPC framing in each
direction. Pingpong has one exchange in flight. Saturated uses 16
connections with depth eight. The rates are medians of three timed runs.
The ratio divides those medians. Latency, client CPU and peak RSS use
the sample at each driver's median rate. Paired cells show pbrs / Tonic.
The last table shows the range of ratios within repeats and the server
CPU percentages in pbrs / Tonic / raw h2 order.

| Transport | Load | RPC | pbrs/s | Tonic/s | Raw h2/s | vs Tonic | p50 µs | p99 µs | CPU µs | Allocs |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| h2c | pingpong | unary | 15,883 | 13,389 | 17,650 | 1.186× | 47.23 / 61.05 | 237.18 / 256.77 | 19.77 / 31.37 | 10.00 / 36.00 |
| h2c | pingpong | stream | 26,520 | 26,070 | 25,640 | 1.017× | 31.07 / 30.08 | 114.05 / 120.13 | 15.46 / 16.03 | 1.00 / 2.00 |
| h2c | saturated | unary | 70,680 | 66,471 | 72,948 | 1.063× | 1601.54 / 1628.16 | 4182.02 / 4591.61 | 5.60 / 9.26 | 11.86 / 36.02 |
| h2c | saturated | stream | 294,148 | 271,381 | 288,307 | 1.084× | 369.92 / 382.21 | 1799.17 / 2015.23 | 2.09 / 2.73 | 1.00 / 2.01 |
| tls | pingpong | unary | 14,189 | 12,957 | 15,874 | 1.095× | 55.36 / 65.06 | 206.85 / 215.81 | 24.24 / 34.26 | 13.00 / 40.00 |
| tls | pingpong | stream | 24,554 | 23,885 | 24,254 | 1.028× | 30.91 / 31.31 | 107.58 / 125.69 | 18.00 / 18.25 | 4.00 / 5.00 |
| tls | saturated | unary | 67,894 | 66,953 | 70,890 | 1.014× | 1754.11 / 1608.70 | 3948.54 / 4485.12 | 6.19 / 9.32 | 12.25 / 36.53 |
| tls | saturated | stream | 303,368 | 276,543 | 287,901 | 1.097× | 363.77 / 391.42 | 1768.45 / 1897.47 | 2.19 / 2.46 | 1.38 / 2.39 |

| Transport | Load | RPC | Wins vs Tonic | Wins vs raw | vs Tonic range | Server CPU % | Client bytes | Peak KiB |
|---|---|---|---:|---:|---:|---:|---:|---:|
| h2c | pingpong | unary | 2/3 | 0/3 | 0.951–1.186× | 80.6 / 73.0 / 76.2 | 5,907.0 / 22,983.0 | 4,612 / 4,100 |
| h2c | pingpong | stream | 1/3 | 2/3 | 0.957–1.023× | 70.0 / 69.6 / 69.4 | 59.0 / 50.0 | 4,664 / 4,116 |
| h2c | saturated | unary | 2/3 | 1/3 | 0.909–1.340× | 99.0 / 95.2 / 99.6 | 6,258.0 / 23,066.8 | 7,480 / 7,488 |
| h2c | saturated | stream | 2/3 | 1/3 | 0.987–1.118× | 97.8 / 94.8 / 98.8 | 121.1 / 104.5 | 8,024 / 8,172 |
| tls | pingpong | unary | 2/3 | 0/3 | 0.991–1.203× | 74.6 / 72.6 / 76.6 | 6,188.0 / 23,294.1 | 5,960 / 6,388 |
| tls | pingpong | stream | 2/3 | 2/3 | 0.899–1.078× | 66.8 / 67.8 / 67.4 | 286.1 / 277.1 | 6,220 / 6,528 |
| tls | saturated | unary | 2/3 | 1/3 | 0.984–1.104× | 99.2 / 95.0 / 98.4 | 6,460.3 / 23,278.1 | 9,224 / 10,072 |
| tls | saturated | stream | 2/3 | 3/3 | 0.975–1.119× | 96.6 / 97.4 / 98.0 | 267.9 / 251.9 | 9,700 / 10,652 |

## Recheck the results

The [launcher](../../../bench/sx/client/run.sh) used CPU 0 for grpc-go
1.85.0 and CPU 1 for each client on a shared AMD EPYC 9V74 host.
After two seconds of warmup, each timing sample lasted five seconds.
Rotating which client ran first gave 72 samples with 35,308,527
exchanges. The 16 separate three-second allocation samples recorded
4,681,330 more. All reported zero errors. The cgroup throttle
counter stayed at 13,142. The single-thread driver and one CPU
per side differ from the standard SX load generator.

Client allocations and requested bytes are per exchange from a separate
glibc counter. Go reports heap allocations including tiny objects every
10 ms using its own runtime counters. Comparing allocation counts across
the two runtimes would mix definitions.

```sh
python3 -B bench/sx/client/report.py docs/evidence/sx-client-go/one-core.jsonl --server go
python3 -B docs/benchmarks/targets.py --sx-clients
```

Use the [source checks and commands](reproduce.md) for new captures.
The [Tonic server run](../sx-client/README.md) used a different client
revision. Comparing those runs cannot isolate the effect of switching
servers. The native SX client and C++ callback server remain unmeasured.
