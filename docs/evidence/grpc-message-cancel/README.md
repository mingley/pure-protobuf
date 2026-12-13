# Cancelling while the client logs a response

**GF-07aa · native HTTP/2 client · dev-loop.** Start with
[the caller-visible behavior](../../service-config.md#what-if-i-cancel-while-the-client-logs-a-response-message).
Two questions matter here. Has the client selected the trailer yet?
Did this RPC return a qualifying error from its own peer?

For cancellation in a custom response decoder, see [the separate decoder
tests and call sizes](decoder.md). That change also lets the message logger
and the reader use the same cancellation flag.

For failures on the request side of a bidirectional stream, see
[when the upload stops during a reply](#when-the-upload-stops-during-a-reply).

## Check the next call

```sh
cargo test --locked -p pbrs-grpc --test telemetry peer_expiry::throttle
cargo test --locked -p pbrs-grpc --lib client::retry::
```

The [generated clients](../../../pbrs-grpc/tests/telemetry/peer_expiry/throttle.rs)
use a scripted HTTP/2 peer. The peer inspects the request path and
`grpc-previous-rpc-attempts`. During cancellation it also checks the
request data and whether the sender has finished. The [sink](../../../pbrs-grpc/tests/telemetry/peer_expiry.rs)
waits for a second thread to finish cancelling before the callback returns.
This controls the order without relying on a sleep.

With just those two telemetry test files on [the previous runtime](https://github.com/mingley/pure-protobuf/commit/74cf20d98a0b73cc6e908e2cca68d00e6cb09f8e),
four of five tests failed. A closed upload could return success after
cancellation during `ServerMessage`. In the no-logger control, three
committed unary errors allowed an extra attempt on the next RPC with
four tokens. The [updated runtime](https://github.com/mingley/pure-protobuf/commit/c7b6ecadbec1e5a72b754a2aacdbf1c243fe7d49)
passed all five tests.

| Scenarios | Count | What the probe checks |
| --- | ---: | --- |
| Unary without a binary logger | 12 | A qualifying peer refusal still debits once after response headers. |
| Immediate trailer logging or expiry in that callback | 96 | The balance follows the selected result. |
| Cancellation during a trailer | 52 | Distinguish a selected peer error from a locally cancelled stream read. |
| Cancellation during a message | 42 | Check a pending response and four queued trailer outcomes across all four shapes and two capacities. Two more cases use a closed upload without a deadline. |

These results cover valid response messages. The tests specify local
client behavior. The [A6 and A16 inventory](../../grfc.md) still lists
open interoperability work.

## Check the cost of creating a call

Run the [replay](replay.sh) from a checkout containing both source
commits. It prints the path of its temporary build directory. The two
archives have independent target directories.

```sh
bash docs/evidence/grpc-message-cancel/replay.sh
```

[The test](construct.rs) creates a lazy channel and an unlogged client.
It constructs and drops each call 32 times to warm up, then counts
[allocation requests](../reflection-person-20261207/pool-reuse/meter.rs)
for 64 calls on one thread. The results below are per call on x86-64
Linux with Rust 1.100.0 and the test profile with debug info disabled.

| Generated client operation | Allocations before / after | Requested bytes before / after |
| --- | ---: | ---: |
| Unary | 1 / 1 | 5,768 / 5,768 |
| Server-streaming | 1 / 1 | 3,240 / 3,240 |
| Client-streaming | 3 / 3 | 4,928 / 4,928 |
| Bidirectional | 3 / 3 | 5,016 / 5,016 |

An earlier local version carried another cancellation handle through
the response future. It requested 5,984 bytes for unary and 5,032 for
client-streaming. The final change records the caller's signal on the
existing log state and checks it immediately after the message callback.
These counts exclude polling, callbacks, network traffic and server work.
They cannot establish RPC latency, throughput or performance against Tonic.

## When the upload stops during a reply

**GF-07af · native HTTP/2 client · dev-loop.** The [caller guide](../../service-config.md#what-if-my-upload-fails-during-a-reply)
shows which read returns `CANCELLED`. Reproduce on [e2f13a4](https://github.com/mingley/pure-protobuf/commit/e2f13a4e83441b9f9e7331b6a78332232b38ea0f)
with the independent `h2` 0.4.19 peer, using an in-memory connection.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging
cargo test --locked -p pbrs-grpc --test binlog_stream_sender accepted_failure_can_lose_to_terminal_response
cargo test --locked -p pbrs-grpc --test telemetry cancelling_during_a_message
```

The [new tests](../../../pbrs-grpc/tests/streaming_final_status/sender_logging.rs)
let the peer read the first request, send one valid reply and withhold
trailers. A test sink pauses inside `ServerMessage` until the upload
queue closes and the [peer](../../../pbrs-grpc/tests/streaming_final_status/live_upload.rs)
observes HTTP/2 `CANCEL`. This makes the order reproducible without a
sleep. Keep production sinks nonblocking.

Three actions run with and without a retry policy on the upload, each
from a full or half-full bucket. All twelve cases check the log's call
ID and sequence numbers, sender closure, caller-visible reads and a new
unary call on the same channel.

- `StreamSender::fail` forwards another call's `INVALID_ARGUMENT` with
  negative pushback. After the reply, the reader gets `CANCELLED` without
  pushback. The client logs one `Cancel` and records no refusal for this call.
- An encoder fails once with `INTERNAL` after `send` accepts the item.
  Both sender failures let the current reply through. In the encoder
  case the log ends at `ServerMessage`.
- Only `CallHandle::cancel` interrupts the current read. It logs one
  `Cancel` and sets the handle flag.

The [probe](../../../pbrs-grpc/tests/streaming_final_status.rs) first
receives `UNAVAILABLE`. With four tokens it spends one, stays above two
and retries once with `grpc-previous-rpc-attempts: 1`. Starting at two,
it stops after one attempt. An extra debit would suppress the first
retry. A success credit of four would enable the second. The peer checks
that original requests carry no previous-attempt header.

A separate generated client reads a successful bidi response to EOF.
With one RPC slot, the channel rejects an overlapping call locally until
the application drops the response object. The peer sees exactly two
requests across the successful stream and the subsequent unary call.

These results cover local request failures with trailers withheld.
A [queued failure](../../../pbrs-grpc/tests/binlog_stream_sender.rs)
can still lose to a completed response. When peer
trailers are already buffered during the callback, check the selected
status and retry balance separately. [A16](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A16-binary-logging.md#L70-L84)
allows races between cancellation and trailers.
