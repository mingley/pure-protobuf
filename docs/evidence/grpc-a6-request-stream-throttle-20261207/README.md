# Retry throttling after client-streaming and bidirectional RPCs

A successful request-streaming RPC restores credit to the same server-wide bucket used by other methods. A peer failure with a selected retryable or nonfatal code, or explicit refusal to retry, consumes one token. A6 specifies the accounting across methods. It separately describes when an implementation can replay buffered request messages. [A6 throttle](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L170-L193) · [Response commitment and replay buffers](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L253-L279)

The table counts the attempts of a **subsequent unary probe**. Each case starts a fresh channel to a grpcio 1.84.0 loopback server. Prime, stream and probe share that channel. Independent channel sharing was outside this screen. The server verifies both protobuf request messages, in order, on every streamed attempt. Most rows have four tokens and a credit of 1.0. The OK and held rows first consume one token using an unrelated unary call. A single successful completion refills the bucket, enabling a retry after the probe's first failure. The other rows start full, where one qualifying failure suppresses that probe retry. Values apply to both client-streaming and bidi except where indicated. [Raw native baseline](baseline.jsonl) · [Native candidate](candidate.jsonl) · [Java](java.jsonl) · [grpcio](grpcio.jsonl)

| Stream outcome | Native at e756bdd | Native candidate | grpc-java 1.86.0 | grpcio 1.84.0 |
|---|---:|---:|---:|---:|
| OK, configured retry policy | 1 | 2 | 2 | 2 |
| OK, no policy for this method | 1 | 2 | 2 | 1 |
| Ordinary headers, then fatal INVALID_ARGUMENT | 2 | 2 | 2 | 2 |
| Ordinary headers, then retryable UNAVAILABLE | 2 | 1 | 2 | 1 |
| Ordinary headers, then fatal code plus –1 pushback | 2 | 1 | 2 | 2 |
| Same explicit refusal without a method policy | 2 | 1 | 2 | 2 |
| Probe while the stream is held open | 1 | 1 | 2 | 1 |
| Locally cancel the started call before the probe | 2 | 2 | 2 | 1 |
| Trailers-only retryable UNAVAILABLE | 2 | 1 | 1 | 1 |
| Trailers-only fatal status with –1 pushback | 2 | 1 | 1 | 2 |
| Ordinary headers then UNAVAILABLE, selected hedging nonfatal code | 2 | 1 | 2 | 2 |
| Bidi receives trailers-only OK and zero replies | 1 | 2 | 1 | 2 |
| Same empty bidi, three prime debits at capacity six | 1 | 1 | 1 | 1 |

The candidate corrected all 17 mismatches in 24 native cases. It restored credit for terminal OK on configured and unconfigured methods and debited selected retryable codes, hedging nonfatal codes, and explicit refusals. Pending and caller-cancelled streams left the budget unchanged.

For the last case, three prime debits leave three tokens. One terminal credit raises the balance to four. The probe's first failure returns it to half, where retries stop. Two credits would permit a retry. The native consumer reads EOF twice in both empty cases. The official C-core parser confirmed that the server received two framed request messages and the client received a single response HEADERS with END_STREAM and END_HEADERS, with grpc-status OK and no response DATA. [Per-direction frames for stream 3](empty-bidi-frames.txt)

In the held and cancel cases a separate TCP signal confirms that the server consumed both request messages, saw the half-close and sent ordinary metadata. The Java client also waits for its public onHeaders callback. Bidi clients receive and verify one reply. The held case keeps the server blocked throughout the probe. In the cancellation case the probe handler waits for the server to observe cancellation before answering. Native drops the opened bidi response stream or cancels the in-progress upload call. CANCELLED is included in the configured retryable statuses so an accidental debit is visible.

The grpcio wheel gates on presence of a retry policy, filters nonretryable statuses, and accounts for a qualifying failure before checking whether the call is committed. It charged local cancellation with CANCELLED configured here. Java credits ordinary response headers on its winning stream. Its retry decision runs before commitment and can charge a trailers-only refusal even for a fatal status. The measured Java results differ for an open call, a committed error, and zero-response trailers-only OK. [C-core decision order](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_filter_legacy_call_data.cc#L531-L592) · [Java on headers](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L899-L914) · [Java commit check](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L962-L973) · [Java qualified failure](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L1076-L1091)

For trailers-only UNAVAILABLE the two official clients replayed the small request sequence once. The peer received both messages again, with `grpc-previous-rpc-attempts: 1` on the second stream. The native kernel sent the caller-driven request stream once in every case. Committed calls had one stream attempt for every peer. This screen covers two small input messages and one connection.

## Forwarding an upstream response

At `afd21a8`, a native server returning its upstream `Streaming<T>` directly
uses the same terminal accounting as an application reading each response.
The relay's downstream consumer verified the first message and final status.
A follow-up unary probe on its upstream channel verified the credit for OK
and debit for an explicit refusal on both server-streaming and bidi. Both
relay regressions failed before the change. The 24 native cases above
were repeated after it and produced byte-for-byte identical observations.
[Public relay tests](../../../pbrs-grpc/tests/streaming_final_status.rs) · [Seven changed source files](relay-source.sha256)

## Replay

Use the Linux x86-64 CPython 3.12 grpcio wheel, Java 21, Rust 1.100.0 and the dependency hashes from the prior hedging screen. Run the native consumer from a checkout at `e756bdd1db8279024507901708d4dd288c5f18c7`. The local baseline executable had SHA256 `0f4a2b4d8a858da29f4d8dab6de6894484d262f46873e963452f94f28881039b`. The candidate runtime is commit `06f71b4`. Its five changed files are recorded in the [source checksum list](candidate-source.sha256). Its local executable had SHA256 `1d1e07058a3bb7aa4cc8c492f3592eb18fe4a688d5230ceaaed512f7831ba86e`. Local checkout paths can change executable hashes. [Peer installation and dependency pins](../grpc-a6-hedge-throttle-20261207/README.md#replay) · [Native client](native.rs) · [Java client](InputPeer.java) · [Official server and Python client](oracle.py)

```sh
repo=$PWD
ev=$repo/docs/evidence/grpc-a6-request-stream-throttle-20261207
# Set work to the scratch directory holding the wheel and jars.
baseline="$work/native-e756bdd"
candidate="$work/native-06f71b4"
git worktree add --detach "$baseline" e756bdd1db8279024507901708d4dd288c5f18c7
git worktree add --detach "$candidate" 06f71b4
builder=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
(cd "$baseline" && python3 "$builder" --source "$ev/native.rs" "$work/input-before")
(cd "$candidate" && sha256sum -c "$ev/candidate-source.sha256" && python3 "$builder" --source "$ev/native.rs" "$work/input-after")
cd "$work"
export PYTHONPATH="$work/wheel"
mkdir -p classes
javac -cp 'jars/*' -d classes "$ev/InputPeer.java"
for client in "$work/input-before" "$work/input-after" grpcio java; do
    python3 "$ev/oracle.py" "$client"
done
GRPC_TRACE=http python3 "$ev/oracle.py" grpcio --case Bidi trailers-ok 2>empty-http.log
rg 'parsing.cc:.*INCOMING.*id:0x00000003|SEND_TRAILING_METADATA.*grpc-status: OK' empty-http.log
```
