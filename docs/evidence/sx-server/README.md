# How the generated gRPC servers compare on SX's workload

**Local dev-loop · December 15, 2026 · [Source `3f13d5a`](https://github.com/mingley/pure-protobuf/commit/3f13d5aae7259298b7d6bd1750794a7ee47ef7a9) · [Reproduce](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-servers)**

At 128 in flight, **pbrs-grpc sustained 1.63–2.59× Tonic 0.14.9's
throughput**. It completed more calls or message exchanges in all
12 paired repeats. At the median rate it used less server CPU per
exchange and had lower p99 latency in each of the four workloads.
None of the four median ratios reached 3×.

With one call in flight the result depended on the operation.
Tonic led TLS streaming by 851 exchanges/s and had lower p99 latency
on that workload and plaintext unary. Plaintext unary took 135 µs
at p99 with pbrs and 87.9 µs with Tonic. The next local test should
alternate server order and profile wakeups for single-message replies
with identical message encoders before attributing the losses to HTTP/2.

Across the 48 timed windows, the load generator verified **21,678,758**
exchanges with zero reported errors.
The 16 separate allocation runs verified 4,382,229 more. No sample
reported an error. The generator used at most 1.22 CPU cores on average
in any timed window. The CPU quota counter recorded no throttling.

## One server core

Every pair below lists **pbrs first, Tonic second**. The ratio is pbrs
throughput divided by Tonic throughput. Wins count the individual
repeats in which pbrs sustained a higher rate. The rate, p99 and
server CPU come from the **same run**, the one with median throughput
for that server. Allocation count and requested bytes per operation
come from a separate pass. See [all samples](one-core.jsonl) for p50,
p99.9, peak RSS, client CPU and individual counts.

`pingpong` means a single outstanding exchange. `saturated` is SX's
name for 128 in flight across 16 connections. Unary rates count RPCs
including trailers. Stream rates count request and response pairs on
open bidirectional streams. A slot waits for a byte-checked reply before
sending again. Stream rates do not measure stream setup, final trailers
or separate RPCs per message.

| Cores | Mode | Load | Operation | pbrs/s | Tonic/s | Ratio | Repeat range | Wins | p99 µs |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | h2c | pingpong | unary | 25,400 | 22,375 | 1.14× | 1.12–1.43× | 3/3 | 135.0 / 87.9 |
| 1 | h2c | pingpong | stream | 31,925 | 30,041 | 1.06× | 0.99–1.11× | 2/3 | 67.3 / 106.2 |
| 1 | h2c | saturated | unary | 104,397 | 63,999 | 1.63× | 1.51–2.50× | 3/3 | 5,697.5 / 6,709.2 |
| 1 | h2c | saturated | stream | 295,636 | 156,541 | 1.89× | 1.79–2.59× | 3/3 | 3,147.8 / 3,383.3 |
| 1 | tls | pingpong | unary | 21,612 | 15,816 | 1.37× | 0.99–1.66× | 2/3 | 105.3 / 301.1 |
| 1 | tls | pingpong | stream | 23,233 | 24,084 | 0.96× | 0.76–1.01× | 1/3 | 211.3 / 167.6 |
| 1 | tls | saturated | unary | 90,846 | 40,166 | 2.26× | 1.44–2.26× | 3/3 | 3,762.2 / 8,609.8 |
| 1 | tls | saturated | stream | 364,776 | 140,685 | 2.59× | 1.72–3.39× | 3/3 | 1,445.9 / 3,369.0 |

| Cores | Mode | Load | Operation | Server CPU µs | Allocations | Bytes | Peak RSS KiB |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| 1 | h2c | pingpong | unary | 18.581 / 23.418 | 11.0 / 35.0 | 9,228 / 22,533 | 2,816 / 2,820 |
| 1 | h2c | pingpong | stream | 14.722 / 15.845 | 1.0 / 1.0 | 128 / 25 | 2,912 / 2,876 |
| 1 | h2c | saturated | unary | 9.521 / 15.499 | 11.0 / 35.02 | 9,307 / 22,617 | 4,656 / 4,448 |
| 1 | h2c | saturated | stream | 3.281 / 6.233 | 1.0 / 1.01 | 133 / 80 | 7,324 / 5,632 |
| 1 | tls | pingpong | unary | 22.672 / 33.255 | 13.0 / 38.0 | 9,438 / 22,815 | 4,084 / 4,812 |
| 1 | tls | pingpong | stream | 20.143 / 19.93 | 3.0 / 3.0 | 284 / 183 | 4,260 / 4,748 |
| 1 | tls | saturated | unary | 10.985 / 24.846 | 12.35 / 37.17 | 9,514 / 22,903 | 6,048 / 6,376 |
| 1 | tls | saturated | stream | 2.741 / 7.093 | 1.25 / 1.84 | 271 / 227 | 8,188 / 7,772 |

The ratio compares the two medians. The range uses same-repeat pairs.
In particular, the TLS stream p99 at 128 in flight favored Tonic in
the second repeat. The median-throughput runs above favor pbrs.
Use all three observations when deciding what to investigate.

## Why did a 54-byte echo request 128 bytes?

In the plaintext single-stream allocation pass, pbrs and Tonic each
averaged one allocation per exchange. Tonic requested 25 bytes. pbrs
requested 128. That average includes occasional large requests.

We repeated the workload under Valgrind DHAT 3.24 with the same release
binaries and kept those timings out of the results. In the
[pbrs profile](pbrs.dhat.gz) the [frame encoder](../../../pbrs-grpc/src/wire/encode.rs)
made 17,995 requests for 59 bytes each (54 bytes plus the gRPC prefix).
Twelve calls to `BytesMut::reserve_inner` during HTTP/2 connection polling
requested another 1,203,912 bytes in total. In the [Tonic profile](tonic.dhat.gz)
17,316 requests through the Prost decoder accounted for 25 bytes each.
DHAT counts the whole process lifetime including warm-up, whereas SX
counts only the measurement window.

Does the extra work start at the 23-byte inline string limit? We varied
the integer widths while keeping the string at 25 bytes, then shortened
the string and widened the integer to hold the message at 54 bytes.
The [size controls](sizes.jsonl) used one second of warm-up and two
seconds of counting. They are distinct from the scored cases.

| Protobuf bytes | String bytes | Mean bytes requested by pbrs per exchange | Connection growth requests in the 25-byte string profile |
| ---: | ---: | ---: | ---: |
| 52 | 25 | 57 | Unprofiled |
| [53](pbrs-53.dhat.gz) | 25 | 58 | 0 |
| [54](pbrs-54.dhat.gz) | 25 | 127–128 | 15 for 1,470,100 bytes |
| [55](pbrs-55.dhat.gz) | 25 | 60 | 0 |
| 54 | 23 or 24 | 124–125 | Unprofiled |

The increase followed the **total frame length** in these controls.
The 54-byte message occupies 68 bytes with both prefixes. Exactly
1,024 such frames fit in the initial [68 KiB read buffer](../../../pbrs-grpc/src/h2_backend/codec/framed_read.rs).
That is a hypothesis to test. The optimized stack identifies connection
polling but does not isolate which reserve, owner or alignment caused
the extra requests. RX-13 tracks the next test with partial reads,
held messages and different starting offsets.

To inspect the archived stacks, run the first command below. To collect
fresh stacks, use the [server setup](../../../bench/sx/README.md#compare-pbrs-grpc-and-tonic-servers)
and a Linux host with Valgrind. The [profile script](profile.sh) changes
the integer fields in temporary inputs and checks the 54-byte input against
the original. It prints call results only to check functionality.
The saved profiles omit the private directory prefix from executable paths.

```sh
d=docs/evidence/sx-server
python3 -B "$d/heap.py"
LOADGEN_CPUS=1-3 bash "$d/profile.sh" "$work/profile"
python3 -B "$d/heap.py" "$work/profile"
```

## What the servers do

Both handlers receive a typed `bench.Small` and return the message.
The stream handler exposes its incoming typed stream as its outgoing
stream. This exercises decoding and re-encoding for every reply. Neither
server receives a precomputed frame. The [pbrs handler](../../../bench/sx/server/src/main.rs)
uses generated pbrs messages and pbrs-grpc. The [Tonic handler](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/call/tonic/src/main.rs)
uses generated Prost messages and Tonic. The rates include both the codec
and transport. For a common-codec comparison see the [separate endpoint
study](../grpc-endpoints-20261214/README.md).

The same [SX load generator](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/call/loadgen/src/main.rs)
drove both, using `h2` 0.4.20. It checks the response against a 54-byte
fixture. Its TLS client allows only TLS 1.3 with AES-128-GCM and checks
`h2` via ALPN. Each server uses its own production TLS provider.
Tonic 0.14.9 used rustls 0.23.46 with AWS-LC. pbrs-grpc used rustls
0.23.49 with Graviola. Both used Tokio 1.54.1 and the same temporary
P-256 loopback certificate.

## Limits of this comparison

The published [SX comparison](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
has 10 codec, 16 server and 24 client cases. These measurements cover
the two Rust servers in eight of the server cases. They cannot rank
the pbrs client, other languages or four-core scaling. Do not divide
these numbers by times from a different host.

This shared Linux x86-64 machine has an AMD EPYC 9V74 and a four-CPU
quota. The server used logical CPU 0. The load generator used CPUs 1–3,
one thread for pingpong and four threads for 128 in flight. SX assigns
four separate cores to the load generator. We have no physical core
isolation or load-generator scaling check here. This is fixed concurrency.
Latency at a matched offered rate remains open.

Each server started afresh for each sample, Tonic first in every pair.
After two seconds warming up, the generator measured five seconds per
timing repeat and three seconds in the allocation pass. SX's
[allocation counter](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/call/alloc/count.c)
uses glibc allocation hooks. It counts requested bytes, including
reallocation, separately from retained memory. We built it with GCC
14.2.0. The Rust builds used 1.100.0, protoc 35.1, optimization level 3,
fat LTO and one codegen unit.

The host could read the pinned source through the repository viewer.
Direct Git access was unavailable. We reconstructed the Rust sources,
manifests, [lockfile](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/Cargo.lock)
and [launcher](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/grpc/run-call.sh)
from the pinned pages and regenerated the [fixtures](../sx-codec/README.md#reproduce-and-interpret).
Cargo's locked build passed. The [wrapper](../../../bench/sx/server/run.sh)
adds the pbrs server command to a temporary copy of the launcher. The
upstream checkout and test harness should be verified directly before
any external comparison.

### Replay without a build

```sh
python3 -B bench/sx/server/report.py docs/evidence/sx-server/one-core.jsonl --cores 1
python3 -B bench/sx/server/test_report.py
```

The [reporter](../../../bench/sx/server/report.py) rejects errors, missing
and duplicate samples, invalid percentile order, incorrect concurrency
and short windows. Smoke tests with builds in progress remain outside
the data. SHA-256 hashes for the measured binaries follow.

```text
23a8360fe7345ea14846f9c2f937fc9f4cb2b6fe572a3d30b221f89e5057dcf4  alloc-count.so
145edbb63dff18487e10ff14efe9f345527fc3dfdb8ddd28d10961ec7de6dbc2  loadgen
d6c87d7cc3aa0c5855e6acab5088e608efa43589979588677887aeac004891c2  server-pbrs
e6853d236ad689d40894dc47dabb75f4b1cf95551a0c164f7cd5baadc7dc3b0e  server-tonic
```
