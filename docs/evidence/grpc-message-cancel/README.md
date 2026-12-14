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
can still lose to a completed response. Compare
[already received trailers](#when-final-trailers-arrive-before-the-first-read)
below. [A16](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A16-binary-logging.md#L70-L84)
allows races between cancellation and trailers.

## When final trailers arrive before the first read

**GF-07ag · native HTTP/2 client · dev-loop.** At [63b552e](https://github.com/mingley/pure-protobuf/commit/63b552e3254ade0b342173c39dd6d100983f1d5b)
the same 12 open-response controls run alongside 72 cases with trailers
already received. See [the caller guide](../../service-config.md#why-did-servertrailer-follow-cancel)
for the difference between `sender.fail` and `handle.cancel`.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging
cargo test --locked -p pbrs-grpc --test streaming_final_status trailer_witness
cargo test --locked -p pbrs-grpc --test closed_upload_precedence
```

### How the test proves the order

1. The [peer](../../../pbrs-grpc/tests/streaming_final_status/live_upload.rs)
   reads request DATA, sends a reply and writes one final HEADERS frame.
   The [write observer](../../../pbrs-grpc/tests/common/peer_write.rs)
   matches the actual stream ID and waits for the entire frame with both
   `END_STREAM` and `END_HEADERS`. A separate test splits the write inside
   the frame header and again inside the payload.
2. Only then does the peer issue an HTTP/2 PING. The test waits for the
   peer to receive the client's ACK before reading the reply. Starting the PING
   at `send_trailers` could let it overtake the queued frame.
3. While `ServerMessage` is paused, the test stops the upload. It waits
   for sender closure and a peer-observed `CANCEL` reset before letting
   the read finish. No timing delay determines which side wins.

### What changes the retry budget?

The [test](../../../pbrs-grpc/tests/streaming_final_status/sender_logging.rs)
crosses three ways to stop an upload with two policy scopes, four peer
statuses and three budget checks per status. The original call never
replays. The next unary call fails once with `UNAVAILABLE`. The peer
checks the attempt count and `grpc-previous-rpc-attempts` on the wire.

| Starting tokens / limit | What a retry tells you |
| --- | --- |
| 4 / 4 | No qualifying error was charged. One debit plus the unary failure would stop the retry at two. |
| 2 / 4, four tokens per success | The call earned a success credit. With no credit the unary failure takes the balance to one. |
| 2 / 4, one token per success, OK cases | A retry here would reveal a duplicate credit. No retry occurred. |
| 6 / 6, error cases | A single debit still permits a retry. Two debits plus the unary failure would block it at three. |

When the writer reached `sender.fail` or the encoder failed, the reader
still got the reply and the buffered peer outcome. OK earned one credit.
`UNAVAILABLE` and `CANCELLED` each cost one token only when listed by the
bidi method's policy. The peer's `INVALID_ARGUMENT` with negative pushback
cost one even without a method policy. The sender forwarded the same code
and pushback from another RPC, so the test also checks for `x-source: peer`.
Explicit handle cancellation interrupted the first read and left the
balance unchanged across all four peer statuses.

This experiment uses the independent `h2` 0.4.19 peer in memory.
The [next comparison](#when-trailers-cross-an-upload-reset) moves
the final write into the callback.

## When trailers cross an upload reset

**GF-07aj · native bidirectional client · dev-loop.** At [0b6bbbf](https://github.com/mingley/pure-protobuf/commit/0b6bbbf7fcdec87fc5f2d45b042741d6bf01b049)
we held the first `ServerMessage` callback open. The peer sent one
valid reply and tried to finish the response. The caller kept the
request stream open until the test triggered a sender failure, an
encoder failure or explicit cancellation. The three new orders
cover 216 cases. [What a caller should do](../../service-config.md#can-the-server-finish-successfully-while-my-upload-fails)
depends on when the client received the status.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status final_write_during_log
cargo test --locked -p pbrs-grpc --test streaming_final_status trailer_witness
cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging
```

### Who saw the final status?

These rows show what happens after `sender.fail` or an encoder
failure. Both preserve the first reply. An explicit `handle.cancel()`
interrupts the first read with `CANCELLED` in every order, logs one
`Cancel`, and leaves the retry budget unchanged.

| Order while logging the first reply | Next read | Binary log after `ServerMessage` | Retry effect |
| --- | --- | --- | --- |
| Client acknowledged a PING sent after the complete trailer frame, then stopped the upload | End of stream or peer error with `x-source: peer` | `Cancel` then `ServerTrailer` for sender failure, only `ServerTrailer` for encoder failure | Account for the selected peer result once |
| Peer wrote the complete frame. The client could read it only after the peer saw the reset | Local `CANCELLED` without peer metadata or pushback | `Cancel` for sender failure, no further entry for encoder failure | None |
| Peer saw the reset before attempting to send trailers. The send failed | Same local `CANCELLED` | Same as the in-flight case | None |

The [peer](../../../pbrs-grpc/tests/streaming_final_status/live_upload.rs)
uses the independently locked `h2` 0.4.19 implementation. The
[write observer](../../../pbrs-grpc/tests/common/peer_write.rs)
requires a complete HEADERS frame carrying both `END_HEADERS` and
`END_STREAM` on the target stream. A successful `send_trailers`
alone only establishes queueing.

For the in-flight order, the test pauses client reads **before** the
peer queues the frame. Once the observer sees the complete write,
the test stops the upload. Client writes stay live. After the peer
sees `RST_STREAM(CANCEL)`, it releases reads and sends a PING.
The test waits for its ACK before letting the callback return.
The ACK establishes progress past the bytes on the connection.
The caller's read, log entries and next RPC establish which result
the application used. A separate control holds a byte in one
direction while the opposite direction still carries data.

### What the next call proves

The [client test](../../../pbrs-grpc/tests/streaming_final_status/sender_logging.rs)
checks both method-policy scopes and the same [three budget checks per
status](#what-changes-the-retry-budget). It verifies the probe's
request count and `grpc-previous-rpc-attempts` values on the wire.
Only a selected `OK` earned a success credit. A selected `UNAVAILABLE`
or `CANCELLED` cost one token when listed in the bidi retry policy.
A selected `INVALID_ARGUMENT` with negative pushback cost one
even without that method policy. The upload itself never replayed.

The [A16 event definition](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A16-binary-logging.md#L78-L84)
allows an event after cancellation. The [A6 throttling rules](https://github.com/grpc/proposal/blob/80f4562cb5f659ab4c7c4ba07e83d9d29b495009/A6-client-retries.md#L159-L167)
define which failures count. This test covers small, single-frame trailers. The following test
checks the same result with a larger field block.

## When the reset falls between trailer frames

[GF-07ak at `112b5fc`](https://github.com/mingley/pure-protobuf/commit/112b5fcf9af65724e707772091fb607315293a10)
ran 288 cases through the native `Channel::bidi` client. A reset
**between** the first and last frame had the same effect as a reset
before the client read any part of the trailers. The caller saw no
partial metadata. [How to read the result](../../service-config.md#what-if-the-final-status-spans-several-frames).

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status split_trailers
cargo test --locked -p pbrs-grpc --test streaming_final_status trailer_witness
cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging
```

### What crossed the reset?

The [test client](../../../pbrs-grpc/tests/streaming_final_status.rs)
used `Channel::from_io_with` and `ChannelConfig::default().max_frame_size(16 * 1024)`.
The decoded header list still fits the default 16 KiB limit. The
independent `h2` 0.4.19 peer encoded a trailer named `x-source` with
`peer`, 12,288 tildes and `end`. At [13 bits per tilde](https://www.rfc-editor.org/rfc/rfc7541.html#appendix-B)
the tildes alone take 19,968 bytes on this peer.

The [observer](../../../pbrs-grpc/tests/streaming_final_status/live_upload.rs)
requires final [HEADERS with `END_STREAM`](https://www.rfc-editor.org/rfc/rfc9113.html#section-6.2)
and without `END_HEADERS`. It then checks for consecutive
[CONTINUATION frames on that stream](https://www.rfc-editor.org/rfc/rfc9113.html#section-6.10)
through `END_HEADERS`. Only after the final byte is written can the
peer start a PING. The single-frame control still requires both flags
on HEADERS. A separate hand-built block tests two CONTINUATION frames
and withholds the last byte.

The table covers sender and encoder failures during the first
`ServerMessage` callback. In each case the caller gets the first reply.

| Client transport at upload reset | Next `message()` | Trailer log and retry budget |
| --- | --- | --- |
| Acknowledged the peer's PING before the first application read | Peer result with the full marker | One `ServerTrailer`, account for the peer result once |
| Acknowledged the PING during the callback | Same peer result | Same log and accounting |
| Received HEADERS and asked for more input, with all CONTINUATION bytes held | Local `CANCELLED` without peer metadata or pushback | No `ServerTrailer` or budget change |
| All trailer bytes held | Same local `CANCELLED` | No `ServerTrailer` or budget change |

In the last two rows the peer wrote the whole block and saw
`RST_STREAM(CANCEL)` before reads resumed. The client could still
write while reads were paused. The callback waited for a PING ACK
after reads resumed. A control puts both frames in one write and
checks that the reader can still stop at the boundary. These checks
establish byte order, without assuming when HPACK decoding started.

[Assertions](../../../pbrs-grpc/tests/streaming_final_status/sender_logging.rs)
compare the complete marker in caller metadata and the untruncated
binary log when a peer result wins. An explicit `handle.cancel()`
interrupts the first read in every order, logs one `Cancel` and
leaves the budget unchanged. Each order has 72 cases across three
actions, two policy scopes, four peer codes and [three budget checks
per code](#what-changes-the-retry-budget). A follow-up unary call
checks the actual retry count and `grpc-previous-rpc-attempts` headers.

The transport here is in-memory HTTP/2. TCP, TLS, other clients'
callback ordering and a live peer sending multiple CONTINUATION
frames still need separate checks.
