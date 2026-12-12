# Who cancelled a live upload?

Both clients received status 1 on every call. The native client logged
`Cancel` when its caller cancelled and `ServerTrailer` when the server
returned `CANCELLED`. With grpc-go, an immediate receive could produce
a trailer even after the caller cancelled. If you handle logs from
multiple SDKs, keep the application's cancellation signal alongside
the status and the recorded event.

## Reproduce the native check

From the repository root, run the [integration test](../../../pbrs-grpc/tests/binlog_stream_sender.rs).

```sh
cargo test --locked -p pbrs-grpc --test binlog_stream_sender live_upload_cancel
```

The HTTP/2 peer reads one complete empty uncompressed message. The
sender stays open and the peer has sent no response headers. The test
then calls `CallHandle::cancel()` or sends a trailers-only error with
`grpc-status: 1` and `grpc-message: peer`. The client logs a header, a
message and exactly one final event with consecutive sequence IDs.
With the synchronous `VecSink`, a local `Cancel` is visible before the
next poll. Calling `cancel()` again after completion adds no event.

## Compare both clients against grpc-go

At `622c31ce35cf8dc59102ea5d011aa2f165a24451`, the [Rust probe](native.rs)
and [Go probe](main.go) used generated clients on plaintext loopback.
They called the same test handlers registered on a grpc-go server via
the official `grpc.testing.TestService` bindings. We used Rust 1.100.0,
Python 3.12 and Go 1.25.3 with [grpc-go pinned at
`dd51b1c90aaf`](../../../tests/interop/go/go.mod). Each cell counts 25
calls. Both clients logged one client header and one message first.

| Client and action after the Go handler reads one message | Client streaming | Bidirectional |
| --- | --- | --- |
| Rust, peer returns `CANCELLED` | 25 trailers | 25 trailers |
| Rust, local `CallHandle::cancel()` | 25 cancels | 25 cancels |
| Go, peer returns `CANCELLED` | 25 trailers | 25 trailers |
| Go, cancel context then immediately call `RecvMsg` | 23 trailers, 2 cancels | 25 trailers |
| Go, cancel context then wait for the terminal log before `RecvMsg` | 25 cancels | 25 cancels |

The Go handler signals receipt only after `Recv` succeeds. For local
cancellation the Rust process keeps the channel open until Go confirms
that the handler context was cancelled. This rules out process exit as
the reason the handler stopped. For peer cancellation both clients check
the message `peer` in the returned status and the logged trailer.

In a second run of 250 calls, the immediate client-streaming receive
logged 24 trailers and one cancel. All other counts matched the table.
The immediate Go receive races the context watcher. [grpc-go finishes a stream once](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf/stream.go#L1192-L1238)
and chooses the event based on the error it sees. [A16](https://github.com/grpc/proposal/blob/master/A16-binary-logging.md#L70-L84)
allows locally generated client trailers. The probe accepts either event
in that race. Waiting for the callback changes the ordering deliberately.

## After the first bidi reply

Keep the request sender open. Read the reply with
`Streaming::message()` or `RecvMsg` before either side ends the RPC.
The [Go server](main.go) waits for the [Rust client](native.rs) to
confirm that it consumed the reply. This rules out cancellation between
the server sending a message and the application reading it.

At [`0b27a78`](https://github.com/mingley/pure-protobuf/commit/0b27a78cb5a66c44be0bac8a62a9e23fe34ddd9c)
we ran each case 25 times in each of two runs with the same pinned
clients and plaintext Go server. All 250 calls returned status 1
on the next read. The first four events in each log were the client
header, client message, server header and server message.

| What happened after the first read | Final event on Rust | Final event on Go |
| --- | --- | --- |
| The server returned `CANCELLED` | 50 trailers | 50 trailers |
| The caller cancelled and immediately read again | 50 cancels | 50 trailers |
| The Go caller waited for the cancellation event before reading | Not exercised | 50 cancels |

Both clients received the message `peer` and `x-origin: remote`
in the peer case and recorded both in the trailer event. In the
local case the Go handler observed context cancellation while the
client was still connected. The immediate Go result is a sample
of the [same race](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf/stream.go#L1192-L1238)
as before headers. An application cannot infer the origin from
status 1 and the event type alone across SDKs.

The native test also checks that the sender closes and a later read
returns `Ok(None)`. For a callback that crosses the deadline, see
[how to check a selected peer error](../../service-config.md#can-logging-change-a-peer-error-into-a-timeout).

## Replay the comparison

Run from the repository root with dependencies available for the
workspace lockfile and the Go interop module. The [consumer builder](../grpc-a6-pushback-20261207/build_native.py)
checks the Rust dependency versions. The two invocations of the Go
driver exercise four Rust calls and six Go calls per iteration.

```sh
set -eu
ev=docs/evidence/grpc-a16-live-cancel-20261212
work=$(mktemp -d)
cp tests/interop/go/go.mod tests/interop/go/go.sum "$ev/main.go" "$work/"
(cd "$work" && go build -mod=readonly -buildvcs=false -o probe .)
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 python3 -B \
    docs/evidence/grpc-a6-pushback-20261207/build_native.py \
    --source "$ev/native.rs" "$work/native"
for i in $(seq 1 25); do
    "$work/probe" "$work/native" >> "$work/rust.log"
    GRPC_BINARY_LOG_FILTER='*' "$work/probe" >> "$work/go.log"
done
LC_ALL=C sort "$work/rust.log" "$work/go.log" | uniq -c
```

The default run covers `StreamingInputCall` and `FullDuplexCall`
before response headers. In the same shell, run the following for
two blocks of bidi calls after a reply. Each iteration makes two
Rust and three Go calls.

```sh
for block in 1 2; do
    for i in $(seq 1 25); do
        "$work/probe" -after-reply "$work/native"
        GRPC_BINARY_LOG_FILTER='*' "$work/probe" -after-reply
    done > "$work/bidi-$block.log"
    LC_ALL=C sort "$work/bidi-$block.log" | uniq -c
done
```

Retries, TLS and other SDKs remain outside this comparison. [Queued sender errors](../../../pbrs-grpc/tests/binlog_stream_sender.rs)
have different timing. The [Go stream API](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf/stream_interfaces.go#L61-L76)
has no equivalent of `StreamSender::fail`.
