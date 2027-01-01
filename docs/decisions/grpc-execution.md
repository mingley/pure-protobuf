# How an RPC runs

A connection owns HTTP/2 state. A call owns its deadline, cancellation signal,
admission permit and response until completion. Each queued frame owns the
data needed to send it. These boundaries apply to all four call shapes.

## From admission to completion

| Stage | Owner | What must hold |
| --- | --- | --- |
| [Client admission](../../pbrs-grpc/src/client/call.rs) | The waiting future | Check cancellation and the original deadline before opening a stream. Refresh the relative timeout immediately before admission. |
| [HTTP/2](../../pbrs-grpc/src/h2_backend/proto/streams/streams.rs) | The connection | Reserve capacity and queue HEADERS under the same lock. Keep the request, its metadata and compression settings on the same stream. |
| [Server admission](../../pbrs-grpc/src/server/connection.rs) | The accepted call | Apply limits before dispatch. Capture one absolute deadline before waiting for a service. A later cap can only shorten it. |
| [Dispatch](../../pbrs-grpc/src/server/dispatch.rs) | The selected handler | Hold the permit through cleanup. Check expiry again after logging, interception and synchronous construction. |
| [Completion](../../pbrs-grpc/src/server/drain.rs) | The response writer | Record the status actually committed, including encoding and admission failures. Preserve it through cancellation, reset and shutdown. |

Default POSTs carry the method path and authority while waiting for capacity.
A nondefault request also owns a mutable HTTP head. Header caches can save
encoding work. A cold worker must produce identical fields, even after a
suspended call moves between workers. [Header tests](../../pbrs-grpc/src/h2_backend/frame/headers.rs)

## Which task polls a handler?

With the default executor and more than one Tokio worker, the
[connection polls each admitted call once](../../pbrs-grpc/src/server/connection/parallel.rs).
A call that completes immediately needs no second task. If it suspends, a
worker takes the same pinned future. The connection keeps a cancellation
guard and waits for the worker to release its lease before returning the
socket slot. Other execution modes keep a set of futures on the connection
and poll the ones that wake.

An upload, and a bidirectional call that is alone on its connection, can stay
on the connection for more than one poll. So can the request stream of a lone
client call. Any of their polls can block protocol progress, including inside
`block_in_place`: a request stream that blocks on another RPC of the same
channel deadlocks.

The first poll can block protocol progress. Move blocking work off the
executor and bound it separately. A deadline cannot interrupt synchronous
code. Exercise [shutdown with busy handlers](../../pbrs-grpc/tests/server_worker_lifetime.rs)
and [sibling calls](../../pbrs-grpc/tests/resource_bounds.rs) when changing
the scheduling policy.

Kalia, Kaminsky and Andersen describe the tradeoff between dispatch and
background work in [Datacenter RPCs Can Be General and Fast](https://www.usenix.org/system/files/nsdi19-kalia.pdf).
Their [event loop](https://github.com/erpc-io/eRPC/blob/de83dab3eab4a0fb19bfc4881c11d4a6b89ff17d/src/rpc_impl/rpc_ev_loop.cc#L6-L30)
flushes pending sends before returning. Here a ready poll makes the handoff
decision, and HTTP/2 still controls when DATA may leave.

## How much work to batch

[OutBatch](../../pbrs-grpc/src/wire/out_batch.rs) limits producer bursts
to 64 messages. Ordinary streaming output targets 32 KiB. A single message
can exceed the target. The application queue, byte budget, per-stream
window and connection window each constrain a different resource.

- Flush ready output when the producer stalls. Watch time to the first reply
  as well as time to the last. A larger batch can improve only one of them.
- Keep the unsent tail and the intended end of stream through partial writes.
  Drop completed payload owners outside the stream and send-buffer locks.
- On a native error, finish the current frame and discard unsent tails before
  ending the RPC. gRPC-Web sends status in the body. If a partial message
  prevents a valid ending, reset the stream.
- Reuse a decoded buffer only after exclusive ownership returns. Charge its
  idle capacity, including spare bytes, against [retention limits](../resource-budgets.md).
  Each compressed gRPC message starts a new compression history. Validate
  every member and frame, including checksums and trailing bytes.

[Tonic's encoder](https://github.com/hyperium/tonic/blob/v0.14.6/tonic/src/codec/encode.rs#L90-L130)
also flushes on producer stalls. [gRPC Core](https://github.com/grpc/grpc/blob/v1.78.0/src/core/ext/transport/chttp2/transport/writing.cc#L410-L448)
bounds a transport write by available credit. Measure those two decisions
separately with the [same codec and one fixed endpoint](../benchmarks/running.md#grpc).

[Current results](../benchmarks/README.md) · [HTTP/2 design](pbrs-h2.md) ·
[Safety invariants](../unsafe-invariants.md#7-native-grpc-and-http2) ·
[Earlier measurements](https://github.com/mingley/pure-protobuf/blob/5f71d1ec8551d8e92d468dacbf86a1d10ba50d42/docs/decisions/grpc-execution.md)
