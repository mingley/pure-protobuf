# HTTP/2 in the native client and server

The [transport adapter](../../pbrs-grpc/src/transport/h2.rs) connects gRPC to
the [embedded backend](../../pbrs-grpc/src/h2_backend/README.md). The backend
started from `h2` 0.4.19. Its stream scheduler, codec and admission path now
include local changes. Pin the repository revision for measurements.
The registry crate remains useful as an independent peer.

## Follow a call

1. The [connection](../../pbrs-grpc/src/h2_backend/proto/connection.rs)
   drives the socket. The [stream store](../../pbrs-grpc/src/h2_backend/proto/streams/streams.rs)
   checks capacity and queues the request under one lock. A cancelled
   waiter must give up its place and wake the next eligible caller.
2. The [header encoder](../../pbrs-grpc/src/h2_backend/hpack/encoder.rs)
   tracks compression state per connection. Even if a previous request
   indexed the same value, a sensitive field must use
   [never-indexed encoding](https://www.rfc-editor.org/rfc/rfc7541#section-6.2.3).
3. The [scheduler](../../pbrs-grpc/src/h2_backend/proto/streams/prioritize.rs)
   admits DATA against both stream and connection credit. The
   [frame writer](../../pbrs-grpc/src/h2_backend/codec/framed_write.rs)
   can copy a complete payload into spare buffer space or hold its owner
   through a partial write. A short prefix and the final success trailer
   can share a vectored write with the body. An unsent chunk always goes
   before the trailer.
   Large payloads that are already queued share a write too, up to eight of
   them or 512 KiB. Waking a receiver that sleeps between writes can cost
   the sender more than the copy. Nothing waits for more payloads, and
   nothing joins a message that credit cuts short.
4. A drain waiter checks resets and queued DATA together. Handing bytes
   to the socket does not confirm application delivery. The
   [retry rules](../retry-contract.md) govern ambiguous failures.

## Why use two window sizes?

By default each side advertises 8 MiB per stream and 16 MiB per connection.
With one unread stream, another stream can still receive data. Multiple
stalled streams can consume the entire connection window. Increasing
credit can help on a long, fast link and increases the data a slow
receiver may have to hold. See [RFC 9113 §5.2](https://www.rfc-editor.org/rfc/rfc9113#section-5.2)
and the [resource limits](../resource-budgets.md).

[Adaptive windows](../../pbrs-grpc/src/bdp.rs) start at 65,535 bytes with a
default cap of 16 MiB. Adaptive mode has separate controls. Check an unread
stream beside a small RPC and measure both throughput and time to the
first reply under [matched settings](../benchmarks/running.md#grpc).

## Validate transport changes

Run the [window tests](../../pbrs-grpc/tests/adaptive_window.rs),
[resource tests](../../pbrs-grpc/tests/resource_bounds.rs) and
[interoperability suite](../../scripts/grpc-interop.sh) on plaintext and TLS
where supported. Exercise short writes and the final status after a reset.
The [ownership checks](../unsafe-invariants.md#7-native-grpc-and-http2)
and [Miri groups](../../scripts/miri-grpc-kernels.py) cover local invariants.
They cannot establish peer compatibility or a bound on process memory.

[RPC scheduling](grpc-execution.md) · [Engine decision](h2-engine.md) ·
[Original alternative and RFC checklist](https://github.com/mingley/pure-protobuf/blob/ce06c7f649417833143bd3146c95f020b5094902/docs/decisions/pbrs-h2.md)
