# Two-message client-streaming replay

## Live and preclosed producers on 2026-12-12

At [47d6a9803](https://github.com/mingley/pure-protobuf/commit/47d6a9803b26c9817331210b0be6541a30cfa252),
all six [native observations](native-live.jsonl) agree with
[grpcio 1.84.0](grpcio.jsonl) and [grpc-java 1.86.0](java.jsonl).
The Python client and server ran again on loopback. The Java rows
come from the archived run. This comparison covers behavior only.

The gated case distinguishes streaming from waiting for all input up
front. The server releases the second message only after it reads the
first. After both messages and half-close it returns trailers-only
UNAVAILABLE. On `1396f6e61bde1f74345361a614416b3375bb9262` that ended
the call. The updated client resends both messages in order, half-closes
and gets OK. The previous-attempt header is absent on the first call
and `1` on the replacement. The five preclosed rows are unchanged.

The [wire regressions](../../../pbrs-grpc/tests/policy_retry.rs) also
drive three messages through a one-slot queue with 24 bytes of frames
and only 16 bytes of send capacity. They check single encoding, gzip,
empty messages, per-attempt logging, deadline and cancellation, admission
recovery and refusal to replay an incomplete or over-budget prefix.
The [shared storage test](../../../pbrs-grpc/src/client/streaming/upload_retry.rs)
gives two concurrent calls space for just one retained envelope. The
second still sends once. The first frees the charge on ordinary headers
while final trailers are still pending.

Run these checks from the implementation checkout. The public driver
commands in [Replay](#replay) work at this revision too. Set `baseline`
to the implementation checkout, use the pinned Python wheel and compare
with `native-live.jsonl`. Repeating with the [guide's method policy](../../service-config.md#retrying-a-small-client-upload)
gave the same six outcomes.

```sh
cargo test --locked -p pbrs-grpc --test policy_retry live_upload
cargo test --locked -p pbrs-grpc --lib live_replay
cargo test --locked -p pbrs-grpc --test streaming_final_status forwarded_peer_failure
cargo test --locked -p pbrs-grpc --features tower --test tower_client
```

**Still open.** The live pump must reach the end of the input before
a retry. Externally supplied Tower streams require caller-managed replay.
The [bidirectional comparison](../grpc-a6-bidi-replay/README.md) covers
both completed requests and senders that remain open at rejection.

## Preclosed producers on 2026-12-12

At [2792b11dd](https://github.com/mingley/pure-protobuf/commit/2792b11dd403554f391047e1be8d6dd895b23075),
the native Rust client matches grpcio 1.84.0 and the recorded grpc-java
1.86.0 results in the five cases with both messages supplied up front.
[New native observations](native-preclosed.jsonl) · [Public API and limits](../../service-config.md#retrying-a-small-client-upload)

| Server behavior | Native attempts and outcome | Peer comparison |
|---|---|---|
| Trailers-only UNAVAILABLE then OK | 2, OK | Matches both |
| Ordinary headers before UNAVAILABLE | 1, UNAVAILABLE | Matches both |
| Negative pushback | 1, UNAVAILABLE | Matches both |
| 25 ms pushback then OK | 2, OK | Matches both |
| Both attempts unavailable | 2, UNAVAILABLE | Matches both |
| Live producer gated on receipt of message one | 1, UNAVAILABLE | Both peers retried and got OK |

The public driver at `c4cd98a57f4238eeda97ff379c20d0abd4170de1`
reproduced [the original native rows](native.jsonl) before the change.
The new regression test also failed there with one attempt instead of two.
The same grpcio loopback server checked both payloads in order, request
half-close, the absence of a previous-attempt header on attempt one and
the value `1` on attempt two. The Python client ran again and matched
[its recorded rows](grpcio.jsonl). The [Java comparison](java.jsonl)
uses the archived run. No new Java run or speed measurement was made.

Rebuild the driver at either revision using the environment under
[Replay](#replay). The driver builds as a separate Cargo consumer with
the workspace dependency versions. For the implementation run, compare
the six output lines with `native-preclosed.jsonl`.

```sh
ev=$repo/docs/evidence/grpc-a6-closed-upload-replay-20261207
python3 docs/evidence/grpc-a6-pushback-20261207/build_native.py --source "$ev/native.rs" "$work/upload"
(cd "$work" && PYTHONPATH="$work/wheel" python3 "$ev/oracle.py" "$work/upload")
(cd "$work" && PYTHONPATH="$work/wheel" python3 "$ev/oracle.py" grpcio)
cargo test --locked -p pbrs-grpc --test policy_retry preclosed_upload
cargo test --locked -p pbrs-grpc --lib concurrent_replays_charge_slots
```

The [wire tests](../../../pbrs-grpc/tests/policy_retry.rs) check the
pushback wait, cancellation, deadline, throttling, exact-fit and overflow
accounting, single encoding of empty and gzip messages, binary log events
and release of send permits. With an unread 128 KiB message the server
can reject before half-close. A complete buffer replays, while an unsent
second batch prevents prefix-only replay. The [storage test](../../../pbrs-grpc/src/client/streaming/upload_retry.rs)
holds simultaneous reservations to check exhaustion and recovery.

## Original observations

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

## Original design constraints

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
