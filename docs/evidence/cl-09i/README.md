# Unary client throughput and call memory

**December 16, 2026 · CL-09i · local dev-loop**

[Main at `af77c38`](https://github.com/mingley/pure-protobuf/commit/af77c385afec565844bfd7928086c1437d9dbf10)
led Tonic 0.14.9 in **16 of 16 throughput pairs** against a fixed
grpc-go 1.85.0 server. Paired medians were 1.11–1.42× Tonic across the
four workloads. No pair reached 2×. With 128 calls in flight over
plaintext, the median p99 was 4,011 µs for pbrs and 3,985 µs for Tonic.
The generated clients use pbrs and Prost 0.14.6 respectively.

[See all four workloads](../../benchmarks/README.md#unary-client-update) ·
[Raw runs](current/rows.jsonl) · [Inputs](current/inputs.json) ·
[Replay and build](running.md)

**We kept the existing call layout.** The [experimental patch](smaller.patch)
reduced the boxed future by 1,296 bytes (25%) and won seven of eight
throughput pairs against main at 128 in flight over plaintext. With one
TLS call in flight, it lost seven of eight on throughput and six of
eight on p99. The paired throughput loss was 8.2% in the first comparison
and 9.3% in the complete repeat. The patch is available here for follow-up.
It is excluded from the public Tonic comparison.

## Where did the allocation come from?

The [earlier profiles](../cl-09h/README.md) recorded 5,176 requested
bytes per unary call under the benchmark driver. The [generated stub
and direct channel probe](unpolled.rs) reproduced the allocation
without that driver, a runtime or a network connection. Both APIs gave
one allocation for zero and 54-byte requests, with and without a timeout.
The handle stayed at 32 bytes across 64 warmed repeats per combination.
[Main](base.txt) · [Experiment](both.txt)

[Channel::unary](../../../pbrs-grpc/src/client/unary.rs) boxes the future.
An async forwarding function also holds the inputs to the attempt
it awaits. The experiment calls the attempt directly and pins the response
future until the cancellation race finishes. The selectors borrow it.
The [selection order](../../../pbrs-grpc/src/client/call.rs) and subsequent
commitment checks stay in place.

| Bytes in the [release builds](layout.txt) | Main | Experiment |
| --- | ---: | ---: |
| Call future | 5,176 | 3,880 |
| Additional boxed response race when using a deadline | 2,088 | 200 |
| Stack reserved on entry to the driver poll | 5,240 | 5,240 |
| Stack reserved on entry to the channel’s unary poll | 4,792 | 4,792 |

The [binary inspection](layout.py) checks individual future layouts
and function entries. The response deadline row measures a separate
future used when the call reaches that phase. The stack rows include
saved registers and fixed reservations. Actual peak stack usage remains
unknown. The [256 KiB stack check](stack.txt) completed 946,922 replies
across both builds with zero errors. We excluded its timing.

## What changed on the wire?

The generated clients send the same 54-byte SX request over a single
connection with one call in flight or 16 connections with eight each.
One CPU runs the client. The same grpc-go peer has three CPUs because
[the earlier single-core peer](../cl-09h/README.md) approached its limit.
This host used an AMD EPYC 9V74 and a four-CPU cgroup. Its throttle
count stayed flat. The run averages below use process CPU divided by
elapsed time. They can hide short bursts.

The two tables compare **main → experiment** on the client. Timing
uses four paired runs in alternating order. Costs are medians per call.
Requested bytes and allocation counts come from two additional pairs.
RSS measures process memory after drain. The rate ratio uses experiment
divided by main. The p99 ratio uses main divided by experiment. Ratios
above 1 favor the experiment.

- main vs Tonic · 5,181,487 verified RPCs, 0 errors · peak run average 2.269 server cores of 3
- patch vs main · 5,669,226 verified RPCs, 0 errors · peak run average 2.364 server cores of 3
- patch vs main repeated · 5,850,999 verified RPCs, 0 errors · peak run average 2.289 server cores of 3
- patch vs Tonic · 4,835,303 verified RPCs, 0 errors · peak run average 2.299 server cores of 3

**First comparison**

| Transport · in flight | Allocations | Requested bytes | CPU µs | RPC/s ratio | p99 ratio | RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain · 1 | 3.00 → 3.00 | 5,259 → 3,963 | 19.50 → 20.59 | 1.037× | 1.032× | 4,782 → 4,658 |
| Plain · 128 | 9.58 → 9.55 | 6,017 → 4,714 | 5.02 → 4.70 | 1.055× | 0.995× | 7,494 → 7,184 |
| TLS · 1 | 6.60 → 6.55 | 5,540 → 4,244 | 22.34 → 21.92 | 0.918× | 0.891× | 6,026 → 6,094 |
| TLS · 128 | 10.11 → 10.12 | 6,222 → 4,924 | 5.08 → 5.01 | 0.980× | 1.026× | 9,094 → 8,976 |

**Complete repeat**

| Transport · in flight | Allocations | Requested bytes | CPU µs | RPC/s ratio | p99 ratio | RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain · 1 | 3.00 → 3.00 | 5,259 → 3,963 | 20.06 → 20.22 | 1.051× | 1.022× | 4,660 → 4,648 |
| Plain · 128 | 9.51 → 9.55 | 6,008 → 4,717 | 4.83 → 4.25 | 1.078× | 1.107× | 7,334 → 7,168 |
| TLS · 1 | 6.66 → 6.72 | 5,540 → 4,244 | 22.54 → 24.16 | 0.907× | 0.895× | 6,026 → 6,110 |
| TLS · 128 | 10.10 → 10.08 | 6,218 → 4,920 | 5.06 → 4.82 | 1.023× | 1.078× | 9,110 → 8,956 |

[First comparison](both/rows.jsonl) · [Full repeat](repeat/rows.jsonl) ·
[Experimental client against Tonic](tonic/rows.jsonl)

The client starts another call after each reply. That changes the offered
load when throughput changes. Compare p99 at matched load and throughput
at equal latency and error limits before using the measurements for capacity
planning. Next, test the forwarding function and response pinning separately
on TLS, including a second server with spare CPU.

## Does the TLS loss also affect Tonic?

We ran both client drivers in both binaries against one warmed grpc-go
server. With one call in flight, the smaller future lost 3 of 4 throughput
pairs. The Tonic driver in the same binaries bypasses `Channel::unary`.
Its paired throughput changed by only 0.2%.

| TLS, 54-byte unary | Original | Experiment | Paired rate | Paired p99 | Paired client CPU/call |
| --- | ---: | ---: | ---: | ---: | ---: |
| pbrs | 15,417/s | 14,375/s | 0.888× | 1.116× | 1.110× |
| Tonic 0.14.9 | 11,188/s | 11,211/s | 1.002× | 0.979× | 0.913× |

Rates are medians. Each ratio is the median of experiment divided by
original within a block. Dividing each pbrs rate ratio by the corresponding
Tonic ratio gives **0.941×** at the median, with a range of 0.811–1.078×.
The loss persists on the median even after accounting for Tonic’s movement.
The spread leaves the cause open. The driver sets no timeout, so these
calls do not exercise the smaller deadline allocation.

[All 425,140 replies](tls-control/rows.jsonl) passed verification with no
errors or CPU throttling. The [binary and fixture hashes](tls-control/inputs.json)
match the first comparison. Keep the smaller future on hold. The [separate experiments](split/README.md)
saved 360 and 936 bytes per call. Each won two of four TLS throughput
pairs, with higher median client CPU per exchange.

## Compatibility

[The focused tests](running.md#verify-behavior) cover dropping a call
before polling, cancellation during decoding, a deadline with queued
headers, hedging, retries, mixed metadata, connection loss and redial.
The [experimental cross-peer checks](interop.json) recorded 164 passes,
34 unsupported cases and zero failures. The [main runtime checks](../typed-serialize-20261216/interop.json)
have the same totals. These include grpc-go, Tonic and native peers
across plaintext, TLS and native mutual TLS.
