# How the generated gRPC clients compare on SX's workload

**Local dev-loop · December 15, 2026 · [Source `c360bdf`](https://github.com/mingley/pure-protobuf/commit/c360bdf0ec32bf4e2e66a56076a8c08e587fdb53) · [Reproduce](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-clients) · [Raw samples](one-core.jsonl)**

On the same one-core Tonic server, the pbrs-grpc client sustained higher
median throughput than the Tonic client in **7 of 8 workloads**. It led
in **18 of 24** paired repeats. The largest median lead was **1.615×**
for a single plaintext unary call in flight. No workload reached 3×.

The clearest loss was one plaintext stream. **Tonic led in all three
repeats**, with a median of 28,622 exchanges/s against 24,027 for pbrs.
At those rates pbrs used 19.56 µs of client CPU per exchange against
16.84 µs, and p99 was 190.85 µs against 92.35 µs. TLS unary with one
call in flight also had a higher p99 for pbrs, despite higher throughput.

Against the preframed raw h2 generator, pbrs led on **2 of 8 medians**
and **9 of 24 repeats**. Both median leads were at 128 in flight on
persistent streams. The server used over 90% of its CPU in all six
median-rate samples for those two cases. There is little room to
distinguish client limits on that server. The native SX client remains
unmeasured here.

## One CPU per side

The first table gives exchanges/s for each driver. The ratio divides
pbrs throughput by Tonic throughput. Paired values list **pbrs / Tonic**.
For each client the latency, CPU and peak memory are from the same
sample as the median rate. CPU, allocation requests and requested bytes
are per exchange. The second table counts higher-throughput repeats
and shows the range of same-repeat ratios. Server CPU lists
**pbrs / Tonic / raw** in client order.

| Transport | Load | RPC | pbrs/s | Tonic/s | Raw h2/s | vs Tonic | p50 µs | p99 µs | CPU µs | Allocs |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| h2c | pingpong | unary | 16,142 | 9,997 | 17,552 | 1.615× | 45.44 / 62.11 | 342.78 / 530.94 | 26.88 / 52.61 | 6.00 / 36.02 |
| h2c | pingpong | stream | 24,027 | 28,622 | 29,960 | 0.839× | 30.53 / 30.72 | 190.85 / 92.35 | 19.56 / 16.84 | 1.00 / 2.00 |
| h2c | saturated | unary | 68,572 | 65,716 | 73,019 | 1.043× | 1625.09 / 1848.32 | 3962.88 / 5541.89 | 10.21 / 15.18 | 11.04 / 36.02 |
| h2c | saturated | stream | 203,199 | 182,847 | 198,335 | 1.111× | 672.77 / 658.94 | 1452.03 / 2363.39 | 4.24 / 4.78 | 1.00 / 2.01 |
| tls | pingpong | unary | 15,817 | 12,466 | 17,433 | 1.269× | 53.57 / 72.38 | 189.06 / 174.97 | 28.32 / 43.63 | 8.00 / 39.02 |
| tls | pingpong | stream | 27,364 | 26,732 | 27,937 | 1.024× | 33.53 / 33.76 | 73.66 / 106.37 | 17.98 / 18.63 | 3.00 / 4.00 |
| tls | saturated | unary | 62,862 | 60,708 | 65,046 | 1.035× | 1888.26 / 2043.90 | 3713.02 / 3983.36 | 12.02 / 16.17 | 12.44 / 37.43 |
| tls | saturated | stream | 178,242 | 166,078 | 172,314 | 1.073× | 737.79 / 742.40 | 1286.14 / 1673.21 | 4.85 / 5.44 | 1.82 / 2.86 |

| Transport | Load | RPC | Wins vs Tonic | Wins vs raw | vs Tonic range | Server CPU % | Client bytes | Peak KiB |
|---|---|---|---:|---:|---:|---:|---:|---:|
| h2c | pingpong | unary | 3/3 | 2/3 | 1.451–1.615× | 49.2 / 49.2 / 51.6 | 5,547.2 / 22,968.6 | 4,732 / 4,032 |
| h2c | pingpong | stream | 0/3 | 0/3 | 0.625–0.915× | 47.4 / 46.2 / 47.8 | 124.9 / 50.0 | 4,972 / 4,036 |
| h2c | saturated | unary | 2/3 | 0/3 | 0.706–1.144× | 89.2 / 95.4 / 95.2 | 6,283.9 / 22,967.9 | 7,652 / 6,820 |
| h2c | saturated | stream | 2/3 | 2/3 | 0.960–1.125× | 96.4 / 93.8 / 94.2 | 134.0 / 100.6 | 9,660 / 7,948 |
| tls | pingpong | unary | 3/3 | 1/3 | 1.269–1.396× | 50.8 / 52.0 / 52.0 | 5,759.2 / 23,210.5 | 6,144 / 6,452 |
| tls | pingpong | stream | 2/3 | 0/3 | 0.901–1.024× | 47.6 / 47.0 / 49.4 | 284.6 / 208.0 | 6,240 / 6,384 |
| tls | saturated | unary | 3/3 | 1/3 | 1.018–1.274× | 93.8 / 97.6 / 96.4 | 6,534.9 / 23,175.5 | 9,316 / 9,716 |
| tls | saturated | stream | 3/3 | 3/3 | 1.015–1.287× | 92.4 / 95.2 / 95.6 | 274.0 / 242.3 | 11,100 / 10,384 |

The 72 timing windows recorded **25,480,595 exchanges** with no
reported errors. The 16 allocation windows recorded 3,514,086 more
with no reported errors. The cgroup throttle counter remained at
18,168. Differences between repeats were substantial. For example,
saturated plaintext unary ranged from 0.706× to 1.144× Tonic.
Treat the small leads as provisional.

## Why do concurrent unary calls allocate more?

In the separate allocation pass the pbrs client went from **6.00 to
11.04 allocations per plaintext unary call**. Tonic used 36.02 at both
loads. Fewer allocations do not guarantee lower memory use. At both
plaintext loads the pbrs process had higher peak RSS than Tonic.

We profiled the same client binary with Valgrind DHAT 3.24.0 and varied
connection count and depth independently. Two allocation sites grew
with either form of concurrency. The first clones the standard
[request header map](../../../pbrs-grpc/src/wire/headers.rs) inside
`grpc_request_miss`. The second allocates the
[HTTP/2 header frame](../../../pbrs-grpc/src/h2_backend/frame/headers.rs)
inside `post_request_boxed_miss`. The table counts allocation requests,
so one map clone can count more than once.

| Connections × depth | Frames | Map allocations | Header boxes | Combined per frame |
|---|---:|---:|---:|---:|
| 1 × 1 | 11,812 | 6 | 1 | 0.001 |
| 1 × 8 | 19,109 | 28,802 | 14,401 | 2.261 |
| 16 × 1 | 11,940 | 20,688 | 10,340 | 2.599 |
| 16 × 8 | 10,810 | 21,214 | 10,607 | 2.944 |

Each denominator counts the 59-byte allocations in `SegSink::reserve_new`,
cross-checked against `metadata_from_response`. The profiles include setup,
warmup and drain. Profiling changes scheduling. The two sites are candidates
for optimization, and their counts cannot be subtracted from the separate
allocation pass. Profile timings are excluded from the scores.

The [header pool](../../../pbrs-grpc/src/h2_backend/header_pool.rs)
retains one request map per thread. The next experiment should count
empty slots and identity misses separately before testing bounded
reuse. Check interleaved authorities, custom metadata, cancellation,
cold workers and retained bytes as well as throughput and tails.
For the single-stream loss, measure the
[upload task](../../../pbrs-grpc/src/client/streaming.rs) and response
wakeups per message independently. A unary header cost cannot explain
a persistent stream's steady-state cost.

[Replay the profiles](heap.py) with `python3 -B docs/evidence/sx-client/heap.py`.
The [control rows](profile.jsonl) all use SX's `saturated` switch so that
the launcher honors the explicit connection count and depth. Only the
local executable path was shortened in the saved profiles. With the
same build environment and Valgrind installed, reproduce them separately.

```sh
bash docs/evidence/sx-client/profile.sh "$work/client-heap"
python3 -B docs/evidence/sx-client/heap.py "$work/client-heap"
```

## What each client does

[Both generated clients](../../../bench/sx/client/src/driver.rs) use the
public API, one independent channel per connection and one outstanding
request per slot. Pingpong uses one connection and one slot. Saturated
uses 16 connections with eight slots each. Each stream slot opens one
bidirectional RPC and keeps it open across warmup and measurement.
A stream exchange means **one request and its response**, not a new RPC.

Each generated client parses the same `Small` input once per connection,
clones the typed request per exchange, serializes it, decodes the echo
and re-encodes it into a reused buffer for comparison. The timed work
includes that check. The canonical message is 54 bytes, or 59 with
the gRPC envelope in each direction, before HTTP/2 and TLS overhead.
This checks the decoded message for this fixture. It cannot detect
unknown wire fields discarded by a decoder.

The raw [SX generator](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/call/loadgen/src/main.rs)
sends a prebuilt frame and checks response bytes directly. It checks
unary trailers but finishes streaming after sending the half-close.
Both generated clients wait for the final status and reject extra
messages after half-close. A failure at any point discards the sample.
Every slot must receive a valid response in both warmup and measurement.

[Live tests](../../../bench/sx/client/src/tests.rs) check socket counts,
in-flight depth, persistent streams and cancellation for both drivers.
The server can return an incorrect reply, send a surplus message, fail
on close or withhold every reply. None of those runs may produce a score.

## Reproduce and interpret

Use the [build and run instructions](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-clients)
for a new comparison. To replay the saved results without compiling, run
these commands at the repository root.

```sh
python3 -B bench/sx/client/report.py docs/evidence/sx-client/one-core.jsonl --server tonic
python3 -B bench/sx/client/test_report.py
```

The [runner](../../../bench/sx/client/run.sh) uses SX's launcher with a
fresh Tonic server per sample. Each sample warms for two seconds. Timed
windows last five seconds. The order rotates from pbrs, Tonic, raw to
Tonic, raw, pbrs and then raw, pbrs, Tonic. Each generated client also
runs once for three measured seconds with independent client and server
allocation counters. The [reporter](../../../bench/sx/client/report.py)
checks all 88 rows, including order, geometry, windows, error counts,
CPU and rate arithmetic, percentiles and the separate allocation pass.

CPU is Linux process user and system time from `/proc` divided by
completed exchanges. RSS and high-water marks are sampled after the
timed work. Allocation counts and requested bytes include reallocations
observed by SX's glibc interposer. They measure process activity over a
window. They do not measure live memory per message. Raw rows have no
`client` tag and no allocation pass.

### Environment and limits

- Linux 6.18.64 x86-64, AMD EPYC 9V74, four-CPU quota. The server ran on
  logical CPU 0 and each client on CPU 1. All three used one load thread.
  Physical core isolation was unavailable. SX's standard saturated raw
  generator uses four threads.
- Rust 1.100.0, protoc 35.1, optimization level 3, fat LTO, one codegen
  unit. Both generated clients share one [locked binary](../../../bench/sx/client/Cargo.lock)
  with Tokio 1.54.1, h2 0.4.21 and rustls 0.23.49. The Tonic client uses
  Tonic 0.14.9, Prost 0.14.6 and AWS-LC. The pbrs client uses the local
  workspace and Graviola. All clients set 1 MiB stream and 16 MiB
  connection receive windows.
- The [original server and load generator builds](../sx-server/README.md#replay-without-a-build)
  use h2 0.4.20 and rustls 0.23.46. The raw generator requires TLS 1.3
  with AES-128-GCM. The generated clients use their default providers and
  trust the same temporary CA. Negotiated ciphers were not recorded.
- [SX revision `a120d8b`](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
  was available through rendered source pages in an earlier run. This
  host could not clone SX directly. We reused those reconstructed sources
  and binaries and [regenerated fixtures](../sx-codec/README.md#reproduce-and-interpret).
  The [hashes](hashes.txt) identify the local files used here.
  Verify against a direct checkout before any upstream comparison.

These closed-loop tests hold concurrency fixed. A faster client also
offers more work to the server. Measuring latency at the same offered
rate, separating codec and transport costs, and checking the server has
capacity left all require further tests. The [coverage audit](../../gap-audit.md#sx-benchmark-coverage)
tracks the native SX client, C++ callback server and grpc-go server.
