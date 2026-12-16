# What does a successful unary reply cost the Rust client?

**December 16, 2026 · CL-09h · SX Small against grpc-go 1.85.0** ·
[Benchmark tables](../../benchmarks/README.md#unary-client-update) ·
[Previous client](https://github.com/mingley/pure-protobuf/commit/10185649e497f2b109dba410a88e9f3a23125645) ·
[Updated client](https://github.com/mingley/pure-protobuf/commit/071d5711a53907ce30d7cb137102dfb095ff62d8)

With one call in flight the client used **3 allocation requests instead of
10** on plaintext and **6 instead of 13** on TLS. At 128 calls in flight
it saved about 2.2 allocations per call on each transport. The client
reuses a small HTTP/2 header map only when every field matches.

## How does it compare with Tonic?

The same executable ran the generated pbrs and Tonic 0.14.9 clients.
Both decoded and re-encoded the 54-byte message, checked its bytes and
required success. This compares the two stacks, including pbrs and
Prost 0.14.6 respectively. Use the [same-codec comparison](../../benchmarks/README.md#grpc-with-the-same-codec)
to isolate the transport on its measured revision.

Values show **pbrs / Tonic**. Throughput and CPU ratios are medians of
four paired ratios. Values above 1 favor pbrs. The other columns show
per-driver medians. Allocation counts come from two separately instrumented
pairs. [All 48 runs](tonic/rows.jsonl) · [Input hashes](tonic/inputs.json)

| Transport · in flight | RPC/s | Rate ratio | CPU µs/RPC | CPU ratio | p99 µs | Allocations/RPC |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain · 1 | 14,734 / 12,209 | 1.174× | 22.57 / 37.26 | 1.633× | 206.66 / 206.21 | 3.00 / 36.00 |
| Plain · 128 | 64,625 / 64,949 | 0.995× | 5.93 / 10.00 | 1.805× | 4,507.65 / 4,911.10 | 9.65 / 36.02 |
| TLS · 1 | 13,600 / 10,566 | 1.266× | 25.41 / 43.04 | 1.706× | 192.06 / 237.38 | 6.00 / 40.00 |
| TLS · 128 | 64,917 / 55,838 | 1.182× | 5.84 / 11.69 | 1.973× | 4,855.81 / 4,986.88 | 10.04 / 36.54 |

pbrs led throughput in **12 of 16 pairs** and client CPU in all 16.
Tonic won three of four plaintext pairs at 128 in flight. No pair
reached 2× throughput. In both 128-call cases grpc-go used 97–98%
of one CPU with pbrs. Check server headroom before attributing a rate
difference to the client. No matched offered-load, common p99 ceiling,
other host or upstream qualification is available.

## What changed versus the previous Rust client?

[Same driver before and after](both/rows.jsonl) · [Inputs](both/inputs.json).
Each ratio favors the change above 1. The p99 ratio uses previous divided
by updated. Comparing the medians directly can give a different answer.

| Transport · in flight | Allocations/RPC | Requested bytes/RPC | Rate ratio | CPU ratio | p99 ratio | Client RSS after drain, KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain · 1 | 10.00 → 3.00 | 5,907 → 5,259 | 0.974× | 1.019× | 0.999× | 4,704 → 4,688 |
| Plain · 128 | 11.87 → 9.64 | 6,260 → 6,010 | 1.009× | 1.016× | 1.054× | 7,418 → 7,344 |
| TLS · 1 | 13.00 → 6.00 | 6,188 → 5,540 | 1.051× | 1.103× | 0.968× | 6,048 → 6,066 |
| TLS · 128 | 12.25 → 10.04 | 6,463 → 6,216 | 1.020× | 1.014× | 1.056× | 9,106 → 8,986 |

The allocation savings repeated in all eight pairs. Timing varied. For
instance, plaintext throughput with one call in flight ranged from
0.868× to 1.046× the previous client. RSS includes the whole process.
The [worker cache](../../../pbrs-grpc/src/h2_backend/header_pool.rs)
keeps one response and one trailer map across the accepted shapes,
each limited to capacity eight. A queued call owns its own fields.

The [headers-only trial](headers.patch) removed four allocations at one
in flight. It lost throughput at 128 in flight on both transports
(0.962× plain, 0.957× TLS), with a TLS p99 ratio of 0.856×.
[Runs](headers/rows.jsonl) · [Inputs](headers/inputs.json). Adding the
success trailer to the comparison covered both halves of the reply.

## Which allocations went away?

The [independent HTTP/2 probe](../cl-09g/shape.cjs) saw only
`content-type: application/grpc` after HTTP 200. The trailer had
`grpc-status: 0` and an empty `grpc-message`. The decoder distinguishes
that explicit empty field from an absent message. Each [Valgrind
DHAT](../cl-09g/README.md) run covered one client process, including setup,
warmup and drain. N counts outgoing 59-byte frames across that lifetime.
The two metadata columns count 48-byte boxes. Map allocations span
both kinds of header blocks. Profiling supplied no timing scores.

| Client | Transport | N | Initial boxes | Trailer boxes | Map clone allocations |
| --- | --- | ---: | ---: | ---: | ---: |
| Previous | [Plain](base/h2c.dhat.gz) | 10,822 | 10,822 | 10,822 | 43,284 |
| Previous | [TLS](base/tls.dhat.gz) | 28,076 | 28,076 | 28,076 | 112,300 |
| Headers only | [Plain](headers/h2c.dhat.gz) | 11,845 | 0 | 11,845 | 23,690 |
| Headers only | [TLS](headers/tls.dhat.gz) | 28,383 | 0 | 28,383 | 56,766 |
| Both | [Plain](both/h2c.dhat.gz) | 11,694 | 0 | 0 | 4 |
| Both | [TLS](both/tls.dhat.gz) | 27,354 | 0 | 0 | 4 |

The other allocation came from `recv_headers_general`. Its 176-byte
allocation fell from once per frame to twice per process in both trials.
Together with the maps and two boxes, that accounts for 648 bytes per
call. The profiles keep every allocation site and shorten local paths
to the binary, fixtures and certificates. A 5,176-byte request still
appears under [Client::drive](../../../bench/sx/client/src/driver.rs)
on every call. Check the generated future and the driver separately to
find its owner.

## Which behavior is covered?

On `1018564` the generated [Greeter client](../../../pbrs-grpc/tests/endpoint_origin.rs)
lost a custom field after a standard reply. The [decoder tests](../../../pbrs-grpc/src/h2_backend/frame/headers.rs)
also observed the previous content type after a dynamic table insertion.
[The correction](https://github.com/mingley/pure-protobuf/commit/7b695d4cd6c7814a0bf10d6a39a5444c9f3a79f9)
invalidates saved blocks on inserts and resizing, verifies exact fields
and preserves [never-indexed](https://www.rfc-editor.org/rfc/rfc7541.html#section-6.2.3)
on regular header values. The independent h2 peer alternates custom
metadata, duplicate and binary fields, compression, HTTP and gRPC errors,
a cancelled stream and another worker on the same connection.
Unit controls also check logging and oversized maps.

The [cross-peer checks](interop.json) passed 164 cases on `071d571`.
The harness lists another 34 as unsupported, including compression
combinations. These totals include both directions and repeated cases
across plaintext, TLS and native mutual TLS.

[Replay and capture commands](running.md)
