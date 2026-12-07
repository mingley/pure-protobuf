# Two-message client-streaming replay

At `ed631498399144cceff581e0c3112f9faa493771`, a configured native client-streaming upload sent one attempt after a retryable trailers-only failure. With both grpcio 1.84.0 and grpc-java 1.86.0, the server received both messages again and returned an OK reply on the second attempt. The server checked each protobuf payload, its position, half-close, and the previous-attempt header. [Native observations](native.jsonl) · [grpcio](grpcio.jsonl) · [Java](java.jsonl)

| Source and server response | Native calls, outcome | grpcio and grpc-java calls, outcome |
|---|---|---|
| Two messages up front, trailers-only UNAVAILABLE then OK | 1, UNAVAILABLE | 2, OK |
| Gated live producer, same responses | 1, UNAVAILABLE | 2, OK |
| Up front, ordinary response headers before UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |
| Up front, trailers-only UNAVAILABLE with –1 pushback | 1, UNAVAILABLE | 1, UNAVAILABLE |
| Up front, trailers-only UNAVAILABLE with 25 ms pushback, then OK | 1, UNAVAILABLE | 2, OK |
| Up front, both possible attempts return trailers-only UNAVAILABLE | 1, UNAVAILABLE | 2, UNAVAILABLE |

The native producer sent both messages and closed its sender before the first poll of the returned call. The public APIs of the official peers accept both messages up front on an already-started call. In the live case a separate TCP signal allowed every producer to send its second message only after the server had received the first. The server saw absent on the first attempt and 1 on each replacement. The positive-pushback row checked recovery, with no delay measurement. [Native driver](native.rs) · [Java driver](ReplayPeer.java) · [Server and Python client](oracle.py)

## Bounded implementation candidate

Begin with a sequential retry policy on native uploads where the sender is already closed at the first poll, all request messages fit in bounded replay storage, and the response is unary. These constraints cover the upfront case. The existing `Streaming::drain_closed_channel` distinguishes closed native channels from live producers, wire-backed input and Tower streams without waiting. Check before the first asynchronous admission wait so eligibility does not depend on TCP or resolver timing. The current upload optimization checks closure after opening HTTP/2 and uses a separate no-deadline path. This screen uses ordinary call deadlines. [Closed-channel test](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/stream.rs#L685-L709) · [Upload dispatch](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/streaming.rs#L2294-L2378)

- Retain the complete sequence of encoded envelopes, including compression flags and per-message boundaries. Encode once, send in order and half-close each attempt. Streaming eligibility depends on the whole request. An overflow must allow the first attempt to finish under its normal send and flow-control limits. The existing single-message replay helper subtracts one five-byte header; applying that formula to a batch would distort its budget. Bound total encoded bytes and envelope/storage overhead, including empty messages. [A6 commitment and buffer overflow](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L253-L281) · [Single-message replay](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/retry.rs#L203-L250) · [Closed upload encoding and permits](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/streaming.rs#L749-L849)
- Keep a shared, bounded capacity for retry storage across calls or require one explicitly. Send-buffer permits can end when HTTP/2 accepts the bytes. Negotiated flow control or an upper bound on each message alone does not bound retained allocations during backoff across many concurrent uploads. Preserve first-send behavior if optional replay storage cannot be reserved. Release retained owners at commitment, cancellation, completion and abandonment. [Native byte-budget scope](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/limits.rs#L18-L37)
- A qualifying trailers-only response leaves policy replay possible. Ordinary response headers commit immediately, even without a reply message. A local reset can hide END_STREAM. Carry the observed response-head classification through the upload result and preserve the existing precedence of local upload failure, errors and simultaneous remote completion. A locally rejected encode, a forwarded application status or an ambiguous reset must not become a new policy attempt. [Native commitment classifier](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/call.rs#L64-L89) · [Upload source and remote completion](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/streaming.rs#L430-L537)
- Reuse the selected call policy, the original monotonic deadline, throttle accounting, backoff and pushback. A policy retry opens a new HTTP/2 stream with the number of prior attempts. Count a policy attempt at dispatch. Record every actual message in Channelz and binary logging. Backoff must release the connection/stream slot and ordinary send permit while keeping the bounded retry owner. Preserve the existing distinction between configured retry and proven transparent retry. [Dispatch, limits and pushback](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/pbrs-grpc/src/client/retry.rs#L169-L316)
- Acceptance needs a compressed and an empty message, an exact budget and an overflowing one, refusal and positive pushback, exhausted attempts, cancellation during backoff, early ordinary headers, concurrent capacity pressure and intact per-message telemetry. Check a live producer that cannot close until an item is actually delivered. The server can process both messages on both attempts, so the guarantee is at-least-once under the selected policy.

Full-duplex replay also has to coordinate response-stream publication and the still-running request writer. A6 allows replay of a fully buffered live source before commitment. Both are separate work beyond this proposed closed-upload increment. [Current service-config scope](https://github.com/mingley/pure-protobuf/blob/ed631498399144cceff581e0c3112f9faa493771/docs/service-config.md#L215-L237)

## Replay

Use the pinned grpcio wheel and Maven jars from the [request-stream throttle control](../grpc-a6-request-stream-throttle-20261207/README.md#replay). Run the native build from the archived baseline and run the commands below with the evidence checkout path in `repo` and the peer scratch path in `work`.

```sh
ev=$repo/docs/evidence/grpc-a6-closed-upload-replay-20261207
(cd "$baseline" && python3 "$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py" --source "$ev/native.rs" "$work/input-replay")
cd "$work"
export PYTHONPATH="$work/wheel"
export INPUT_PEER_CP="$work/classes:$work/jars/*"
mkdir -p classes
javac -cp 'jars/*' -d classes "$repo/docs/evidence/grpc-a6-request-stream-throttle-20261207/InputPeer.java" "$ev/ReplayPeer.java"
for client in "$work/input-replay" grpcio java; do
    python3 "$ev/oracle.py" "$client"
done
```
