# Server-streaming retry-throttle outcomes

An official grpcio 1.84.0 server sent ordinary initial metadata and one valid protobuf reply before the stream ended or was held open. One channel shared a retry-throttling bucket across the streaming method and a unary probe. The probe always returned trailers-only `UNAVAILABLE` on its first attempt and a validated protobuf reply on its second. A single server entry means the retry was suppressed. Two mean the retry was allowed; the server required `grpc-previous-rpc-attempts` to be absent, then `1`. Each case ran in a fresh process. [Public native client](native.rs) · [Official client, server and controls](oracle.py)

In the standard cases the bucket starts at four tokens with a credit of 2.0 per successful call. A failed priming call with `-1` pushback removes one token, leaving three. The probe's first qualifying failure then reaches the threshold of two unless the streaming call has earned credit. In the held case the server cannot finish until the stream is cancelled, and the probe runs while the client still owns the stream. In the abandonment case the native client drops the stream after the first item and grpcio explicitly cancels it. Both require the server to observe cancellation before it answers the probe. [A6 success and failure rules](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L181-L193)

| Stream condition | Native 84a79e8 probe attempts | Native candidate probe attempts | grpcio probe attempts |
|---|---:|---:|---:|
| No stream, primed bucket | 1 | 1 | 1 |
| Held after first reply, probe before cancellation | 2 | 1 | 1 |
| Final OK consumed | 2 | 2 | 2 |
| Final OK on a method without a retry policy | 2 | 2 | 1 |
| Final INVALID_ARGUMENT consumed | 2 | 1 | 1 |
| Final UNAVAILABLE consumed | 2 | 1 | 1 |
| Abandoned after first reply, cancellation observed | 2 | 1 | 1 |
| Full bucket, final INVALID_ARGUMENT | 2 | 2 | 2 |
| Full bucket, final UNAVAILABLE | 2 | 1 | 1 |
| Full bucket, final INVALID_ARGUMENT with explicit do-not-retry pushback | 2 | 1 | 2 |
| Read final OK twice with a single-credit boundary | 1 | 1 | 1 |

The full-bucket cases omit priming. After committed `INVALID_ARGUMENT`, the official client allows the probe retry. After committed `UNAVAILABLE`, it suppresses that retry. The C-core retry trace in the latter case recorded `retries already committed` for the stream, then `retries throttled` for the probe. Its implementation accounts for a qualifying failure before checking commitment. The additional negative-pushback case leaves the status non-retryable and exposes C-core’s status-first decision order. The stream itself had exactly one server entry wherever it was invoked. For the repeated-EOF control, three priming refusals reduce six tokens to three. With a 1.0 credit, one successful completion still suppresses the probe while a duplicate credit would allow it. [C-core decision order](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_filter_legacy_call_data.cc#L531-L585) · [Official observations](official.jsonl)

A6 credits a successful RPC irrespective of method. This grpcio wheel omits credit for unconfigured methods, also observed in the [unary throttle screen](../grpc-a6-throttle-20261207/README.md). In pinned grpc-go v1.85.0-dev, reading ordinary headers commits the attempt, and server-streaming `RecvMsg` finishes the stream when it reaches the end. `finish` maps EOF to success, guards repeated completion, and credits only a successful RPC. Go's retry decision returns early for committed attempts, before the qualifying-status debit. Go received source review only. [Go header commitment](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L985-L1000) · [Go receive and finish](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L1133-L1159) · [Go completion guard](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L1192-L1206) · [Go success credit](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L1240-L1242) · [Go retry gate](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L812-L818)

The native candidate produced the expected probe decision on all eleven cases. It withheld credit while the server was blocked, after errors and after consumer abandonment. It credited successful completion on both configured and unconfigured streaming methods. The high-bucket checks distinguished a qualifying failure and an explicit refusal from a fatal status alone. All calls used the native default-feature transport over plaintext loopback TCP. The experiment did not exercise hedging, transparent retries, concurrent config replacement, or cancellation before receiving headers. An external path consumer built the formatted source shipped in [dd7f6b0](https://github.com/mingley/pure-protobuf/commit/dd7f6b016f20f1dd3604cec4b4da1690615d7774). The recorded checksums cover the five changed production files and two associated integration-test files. The external consumer compiled the production code. All seven checksums matched before and after the 11-case run. The candidate executable SHA-256 was `69cc6a4ac425da109a6d772697e67a6b08920bd82403d8a330056b902793f45b`. [Source checksums](candidate-inputs.sha256) · [Candidate observations](candidate.jsonl)

## Replay

The native baseline used Rust 1.100.0 and the lockfile at `84a79e840bca6f58665ed1d275e9dd1063036c75`. The native executable SHA-256 was `1f92c06b94b59e93e65ec7b8470941f6426339fa998e0cedf10b3c41c73a1f9f`. Use CPython 3.12 and the [hash-pinned grpcio wheel](../grpc-a6-pushback-20261207/README.md#replay). Run from the target source checkout, using the absolute evidence path for versions that predate this directory. [Baseline observations](baseline.jsonl)

```sh
evidence=$PWD/docs/evidence/grpc-a6-stream-throttle-20261207
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py"
python3 docs/evidence/grpc-a6-pushback-20261207/build_native.py --source "$evidence/native.rs" "$work/stream-throttle"
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py" "$work/stream-throttle"
```
