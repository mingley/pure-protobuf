# gRPC: full results

Every recorded comparison between `pbrs-grpc` and Tonic. For the short
version, see [results at a glance](README.md#pbrs-grpc-vs-tonic).

**On this page:** [How to read the tables](#how-to-read-the-tables) · [Latest](#latest-results) · [Same codec](#grpc-with-the-same-codec) · [Native codec](#native-codec-with-pbrs-grpc) · [First replies](#two-replies-from-a-fixed-tonic-server) · [Server changes](#server-changes-since-this-matrix) · [Workers](#client-workers) · [Connections](#connection-count) · [Longer streams](#longer-streams) · [Scheduled calls](#scheduled-calls) · [Application workloads](#sx-workloads)

## How to read the tables

- **Pair** compares a pbrs-grpc client and server with a Tonic client and
  server. **Server** changes only the server and keeps a Tonic client.
  **Client** changes only the client and keeps a Tonic server.
- **Before** is the previous pbrs-grpc revision in the same study.
- Rates are completed calls per second. Above 1× favors pbrs-grpc.
- Ratios are medians of ratios taken within each block, so dividing two
  displayed medians can give a different answer.
- **p99** is the time that 99% of calls beat. **CPU** is processor time per
  call.
- **Closed loop** means a new call starts only when an old one finishes. A
  slow stack then receives less load, so these runs measure throughput and
  do not rank latency.

Unless a section says otherwise, results come from December 19 to 22, 2026 on
a shared AMD EPYC 9V74, Linux x86-64, with four CPUs of quota. Shared hosts
are noisy: identical builds differed by a median 11% to 17% in the
[worker study](#client-workers).

## Latest results

The [December 31 study](../evidence/endpoints-20261231/README.md) measured the
same nine workloads after changes to large streams, TLS and ping-pong, on an
Intel Xeon with four CPUs. It also covers 64 KiB and 1 MiB messages, other
loads and TLS. The tables below are older.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/grpc-vs-tonic-dark.svg">
  <img src="charts/grpc-vs-tonic.svg" width="760" alt="Dot plot of pbrs-grpc throughput relative to Tonic for nine workloads, with each of six blocks. Every block favors pbrs-grpc.">
</picture>

## gRPC with the same codec

[Before](https://github.com/mingley/pure-protobuf/commit/eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545) · [pbrs](https://github.com/mingley/pure-protobuf/commit/9561e10120e3a81f6d4b37bf705421830df9aaa3) · Tonic 0.14.6 · Prost 0.14.4 · [All nine endpoint pairs](../evidence/scheduling-20261219/readers/prost.csv)

Completed RPC/s over plaintext loopback. One connection, two workers per
endpoint, eight calls in flight and 1 KiB per message. Six blocks reverse
order and swap CPU placements after each pair. **vs Before** is the paired
change in native throughput. **Pair** compares both native endpoints with
both Tonic endpoints. **Server** fixes the client at Tonic. **Client**
fixes the server at Tonic. Ratios use matched blocks, so dividing two
column medians can give a different answer.

| Work | Before | pbrs-grpc | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 52,676 | 64,410 | 40,871 | +5.0% | 1.625× | 1.019× | 1.166× |
| 2 replies | 37,549 | 39,107 | 30,571 | +1.6% | 1.303× | 1.069× | 1.286× |
| 4 replies | 41,041 | 37,902 | 29,888 | −5.2% | 1.210× | 0.994× | 1.177× |
| 8 replies | 36,210 | 36,432 | 25,041 | −0.1% | 1.421× | 1.095× | 1.433× |
| 128 replies | 5,455 | 6,093 | 4,501 | +6.9% | 1.342× | 1.274× | 1.034× |
| 8 uploads | 55,631 | 34,302 | 31,254 | −37.4% | 1.062× | 1.119× | 1.195× |
| 128 uploads | 6,798 | 7,021 | 5,404 | +6.5% | 1.334× | 1.084× | 1.144× |
| 8 ping-pongs | 7,398 | 7,678 | 7,428 | +8.4% | 1.046× | 0.960× | 1.009× |
| 128 pipelined | 4,466 | 4,275 | 3,212 | −3.0% | 1.311× | 1.230× | 1.086× |

### Native codec with pbrs-grpc

[All nine endpoint pairs](../evidence/scheduling-20261219/readers/pbrs.csv) · Generated pbrs messages on native endpoints and Prost on Tonic.

| Work | Before | pbrs-grpc | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 46,745 | 48,392 | 32,580 | +3.5% | 1.526× | 1.166× | 1.344× |
| 2 replies | 37,458 | 44,854 | 36,265 | +22.5% | 1.375× | 0.993× | 1.168× |
| 4 replies | 36,016 | 40,865 | 29,698 | +17.0% | 1.358× | 0.997× | 1.289× |
| 8 replies | 31,895 | 39,502 | 26,619 | +11.4% | 1.382× | 1.010× | 1.357× |
| 128 replies | 5,824 | 6,323 | 4,829 | −1.8% | 1.309× | 1.143× | 0.993× |
| 8 uploads | 48,910 | 37,657 | 29,398 | −18.2% | 1.246× | 1.094× | 1.399× |
| 128 uploads | 8,051 | 8,384 | 6,039 | −0.5% | 1.282× | 1.293× | 1.197× |
| 8 ping-pongs | 10,070 | 9,204 | 7,720 | −9.1% | 1.145× | 0.957× | 1.067× |
| 128 pipelined | 4,278 | 4,321 | 3,203 | +2.9% | 1.334× | 1.190× | 1.059× |

Both native pairs led Tonic on the nine paired medians. With Prost
four workloads won every block. With generated pbrs six did. Both
pairs won four of six ping-pong blocks. Against Before each pair lost
four workloads. Eight uploads fell 37.4% with Prost and 18.2% with
pbrs. In the [65,536-call repeat](../evidence/scheduling-20261219/readers/uploads.md)
the Prost pair trailed Before by 1.3% (4/8) and generated pbrs by
5.0% (3/8). With Tonic serving, changing just the client cost 5.8%
and 6.4% respectively. Both pairs beat Tonic in all eight longer blocks.

The Prost server trailed Tonic on four replies and ping-pong, winning
two blocks in each case. The generated server trailed on two replies
(3/6), four replies (3/6) and ping-pong (1/6). The Prost client led on
all nine medians but split ping-pong three each way. The generated
client trailed on 128 replies at 0.993× (3/6).

[Block wins, CPU and latency with Prost](../evidence/scheduling-20261219/readers/prost.md) · [Generated pbrs](../evidence/scheduling-20261219/readers/pbrs.md) · [Method and replay](../evidence/scheduling-20261219/readers/)

### Server changes since this matrix

Two later server changes, both from December 31, are not in the tables
above. Each used a Tonic client. Per-block samples were not kept.

- [Gathered writes](../evidence/server-gather-20261231/README.md) reached
  1.925× Tonic on eight ping-pongs with one busy server CPU, up from 1.305×.
  With idle CPUs, ping-pongs stay level with Tonic from four calls in flight.
- [Upload placement](../evidence/upload-placement-20261231/README.md) moved
  eight uploads from 0.975× to 1.107× Tonic with two CPUs per endpoint.

### Two replies from a fixed Tonic server

One connection, 256 streams, Prost on both ends and two 64-byte replies
10 ms apart unless marked. Rates and first-reply p99 in ms are medians
of six closed-loop runs on December 31. Ratios compare the client at
d6d41640 with 67109277 and Tonic 0.14.6 within each block.

| Calls in flight | pbrs RPC/s | vs previous | vs Tonic | Previous p99 | pbrs p99 | Tonic p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 10,821 | 1.002× | 1.008× | 1.70 | 1.62 | 2.35 |
| 512 | 21,442 | 1.056× | 1.074× | 17.84 | 16.41 | 19.33 |
| 1,024 | 21,478 | 1.059× | 1.075× | 45.72 | 40.97 | 47.99 |
| 512, no pause | 62,141 | 1.067× | 1.331× | 13.66 | 13.21 | 16.33 |

Freed stream slots go to the oldest waiting request, and a few requests
queue on the connection ahead of a free slot. Against the client before
both changes, a separate run at 1,024 was 1.039× on throughput and cut
first-reply p99 from 174.6 to 40.6 ms. Its median rose from 26.2 to 36.1 ms,
with Tonic at 40.1. No scheduled case in the earlier run met the lag limit.

[Method, every case and replay](../evidence/slot-order-20261231/)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="charts/grpc-first-reply-dark.svg">
  <img src="charts/grpc-first-reply.svg" width="760" alt="Bar chart of first-reply p99 for a pbrs-grpc client and a Tonic client against the same Tonic server. The pbrs-grpc client is lower in all four loads.">
</picture>

Earlier admission orders [stayed disabled](experiments.md#stream-admission-order).

Older build-to-build checks, the final status fix and server DATA limits are in
[gRPC history](grpc-history.md).

### Client workers

With a [fixed Tonic server](../evidence/scheduling-20261219/readers/workers/)
and eight 1 KiB uploads per call, one client worker improved both
clients over two. Each row compares the same build on the same two
CPUs over 16 blocks. The server always ran two workers. Rates are
paired medians. CPU and p99 are medians in µs per call.

| Client | One / two RPC rate | Wins | CPU one | CPU two | p99 one | p99 two |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 9561e101 with Prost | 1.226× | 14/16 | 15.11 | 35.02 | 369.4 | 442.9 |
| Tonic with Prost | 1.257× | 16/16 | 25.02 | 51.80 | 440.8 | 584.9 |
| 9561e101 with pbrs | 1.210× | 15/16 | 14.88 | 34.26 | 380.9 | 457.1 |
| Tonic with Prost in the pbrs blocks | 1.275× | 16/16 | 25.94 | 50.58 | 498.3 | 639.7 |

The [full comparison](../evidence/scheduling-20261219/readers/workers/cases.md)
includes eb064ec5 and a second run of the same 9561e101 binary. At
two workers, 9561e101 reached 0.998× eb064ec5 with Prost and 1.015×
with pbrs. Identical builds differed by a median 17.1% and 11.1%.
The previous fixed-server losses did not repeat consistently. The
endpoint tables continue to use equal worker counts.

With a [fixed 94a5e8b8 server](../evidence/upload-20261219/cpu),
the 41c2c2a1 client lost 10.0% on unary in a separate 12-block
repeat. Even runs of the same binary differed by a median 30.4%.

Another eight blocks varied only the client's worker count within
each release. With one worker instead of two, the measured client's
unary rate rose 92.8% and client CPU fell 65.3%. The rate rose 58.6%
for eight uploads and 21.6% for ping-pong, but fell 20.0% for 128
replies, 6.2% for 128 uploads and 5.5% for pipelining. Both releases
showed the same directions. The standard comparisons keep two workers
per endpoint.

### Connection count

At [41c2c2a1](https://github.com/mingley/pure-protobuf/commit/41c2c2a19764dc5e10869b199115161df9f9e970)
the [one versus four comparison](../evidence/scheduling-20261219/connections.md)
held both endpoints at two workers with eight calls in flight in total.
Four connections helped 35 of 36 paired medians across all combinations
of client and server. The native pair lost 16.9% on the pipeline.
At [equal connection counts](../evidence/scheduling-20261219/pool-peers.md)
the native pair trailed Tonic at four connections on 128 replies (0.771×,
1/8 wins) and 128 uploads (0.874×, 3/8). These dev-loop controls predate
the current matrix. Both client experiments remain disabled.

### Longer streams

These earlier checks compare [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a)
with 779b6093 and Tonic. Each row uses Prost and holds one endpoint fixed for 12 blocks.
[Uploads](../evidence/kernel-rpc-20261219/uploads.csv) use 16,384 RPCs
of 128 × 1 KiB per cell. [Replies](../evidence/kernel-rpc-20261219/transfers.csv)
use 432 RPCs of 64 × 128 KiB. Columns show RPC/s for the endpoint
that changed. Wins count blocks faster than Before.

| Work | Fixed endpoint | Before | pbrs | Tonic | vs Before | Wins | vs Tonic |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Uploads | Tonic server | 6,565 | 6,864 | 5,961 | −0.1% | 5 | 1.11× |
| Replies | Before client | 192 | 183 | 183 | −0.1% | 6 | 0.99× |
| Replies | Tonic client | 180 | 191 | 192 | +2.0% | 7 | 0.94× |

The short upload test with a fixed Tonic server gave the native client
0.94× Tonic's rate for 128 messages. In the longer run the native
client won 10 of 12 blocks against Tonic. For large replies, the
native server trailed Tonic with both fixed clients.

### Scheduled calls

**No valid latency ranking.** [108 untraced runs](../evidence/upload-20261219/scheduled.csv)
tested all nine endpoint pairs. Before and Tonic ran at [94a5e8b8](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85).
The second native build ran at [8d143e42](https://github.com/mingley/pure-protobuf/commit/8d143e42eecc06889c7a6dbcf983b0f4760135c4)
before the client wake and blocked DATA changes. All used Prost,
four 1 KiB replies, one connection and 128 permits. Each rate has
six blocks. Cells report offers rejected locally and runs with
complete delivery. Every dispatched call completed.

| Client → server | Rejected / 30,720 at 3,250/s | Complete | Rejected / 61,440 at 6,500/s | Complete |
| --- | ---: | ---: | ---: | ---: |
| Before → Before | 86 | 5/6 | 281 | 4/6 |
| Before → pbrs | 297 | 3/6 | 1,194 | 2/6 |
| Before → Tonic | 66 | 3/6 | 1,167 | 2/6 |
| pbrs → Before | 67 | 5/6 | 1,160 | 2/6 |
| pbrs → pbrs | 128 | 5/6 | 1,342 | 1/6 |
| pbrs → Tonic | 349 | 3/6 | 191 | 5/6 |
| Tonic → Before | 220 | 4/6 | 648 | 4/6 |
| Tonic → pbrs | 313 | 4/6 | 1,561 | 1/6 |
| Tonic → Tonic | 202 | 4/6 | 1,933 | 1/6 |

Of 829,440 offers, 11,205 missed dispatch. In the 58 runs without
losses, median scheduling lag reached 71–83% of median completion
latency. All exceeded the [10% limit](../benchmark-contract.md).

A [separate trace](../evidence/upload-20261219/README.md#active-calls-when-the-first-offer-fails)
followed each permit at the first rejection. Of 1,280 active calls
in the ordinary runs, 554 were waiting to start and 726 had started
without validating a reply. With deliberately delayed replies,
all 256 active calls had seen their first reply.

Three changes to the load generator's clock
[stayed disabled](experiments.md#scheduled-load-generators).

### Overload

[All 54 earlier overload trials](../evidence/recovered-comparison-20261219/overload.csv)
dropped offers. The [previous comparison](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#overload)
includes the saturation rates and warmup details.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)

## Next steps

- [Reproduce these numbers](running.md#grpc)
- [Build your first service](../guides/first-service.md)
- [Changes that stayed disabled](experiments.md#grpc)
