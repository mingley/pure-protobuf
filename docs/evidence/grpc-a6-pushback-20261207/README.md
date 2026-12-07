# A6 retry backoff after server pushback

A retryable trailers-only response may supply a nonnegative `grpc-retry-pushback-ms`. A6 uses that exact delay for the next policy retry. The following retry without pushback starts at `initialBackoff` with jitter. Consecutive unpushed retries multiply the base up to `maxBackoff`; another accepted pushback restarts that sequence. The original attempt still counts toward `maxAttempts`, and the original call deadline covers every attempt. [A6 pushback](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L203-L209) · [Attempts and backoff](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L97-L113)

## Official peer observations

The public Python `grpcio 1.84.0` client called a generic unary and a generic server-streaming method on loopback TCP. Every server attempt returned trailers-only `UNAVAILABLE`; only the second included pushback. The client used five total attempts, initial backoff 60 ms, multiplier 4, maximum 800 ms and a five-second call deadline. The timer values below came from C-core's retry trace. [Public API replay](oracle.py) · [Server-observed attempt metadata and arrival intervals](observations.jsonl)

| Shape | Pushback (ms) | C-core scheduled delays (ms) | Server attempts | Terminal status |
|---|---:|---|---:|---|
| Unary | 25 | 63, 25, 67, 227 | 5 | UNAVAILABLE |
| Server-streaming | 25 | 54, 25, 68, 210 | 5 | UNAVAILABLE |
| Unary | 0 | 50, 0 | 2 | DEADLINE_EXCEEDED |
| Server-streaming | 0 | 61, 0 | 2 | DEADLINE_EXCEEDED |

The positive cases confirmed both the reset and the next multiplication. The server received `grpc-previous-rpc-attempts` absent, then 1, 2, 3 and 4. With zero, the same wheel scheduled a zero-millisecond timer and the server saw no third attempt before the deadline. A separate initial unary trial also stopped after scheduling zero. The observed zero behavior differs from A6's immediate retry. This experiment did not identify the cause or exercise a transparent transport retry.

The wheel trace identifies C-core's legacy call path. Its configured-retry guard increments the cumulative attempt count. Its timer handles nonnegative pushback by resetting a separate backoff object. The source files for this path, the newer interceptor, and the backoff implementation are byte-identical at the repository's pinned `d1487957` and the official v1.84.0 tag `3252a89f`. [Attempt guard](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/src/core/client_channel/retry_filter_legacy_call_data.cc#L578-L602) · [Timer dispatch](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/src/core/client_channel/retry_filter_legacy_call_data.cc#L1873-L1914) · [Backoff progression](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/src/core/util/backoff.cc#L29-L44) · [Newer interceptor](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/src/core/client_channel/retry_interceptor.cc#L96-L129)

The pinned Go client likewise checks the cumulative limit, accepts a single nonnegative pushback, resets a separate counter and increments that counter only for ordinary backoff. Before policy handling, Go checks for transport-level transparent retry. C-core similarly routes transparent attempts separately from calls to `ShouldRetry`. A6 excludes them from the configured attempt limit. These observations come from the pinned sources. [Go policy retry](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L833-L901) · [Go transparent path](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L812-L831) · [C-core transparent path](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/src/core/client_channel/retry_filter_legacy_call_data.cc#L1107-L1142) · [A6 budget](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L298-L308)

## Replay

On CPython 3.12 and Linux x86-64, use the hash-pinned PyPI manylinux wheel. The initial and multiplied policy delays vary with jitter. The trace records the client timer choice, while each JSON line reports elapsed time between server-handler entries. [Published wheel](https://pypi.org/project/grpcio/1.84.0/#files)

```sh
work=$(mktemp -d)
printf '%s\n' 'grpcio==1.84.0 --hash=sha256:b44f0a0fc7bc6677d38cc80bca1a32814ce6c8f200fb8b3c1a61c9d77eaefbf3' > "$work/requirements.txt"
python3.12 -m pip install --no-deps --only-binary=:all: --require-hashes --target "$work/wheel" -r "$work/requirements.txt"
GRPC_TRACE=retry PYTHONPATH="$work/wheel" python3.12 docs/evidence/grpc-a6-pushback-20261207/oracle.py 2>"$work/retry.log"
grep 'retrying failed call in' "$work/retry.log"
```

## Native client against the official server

The patched native client used `Channel::connect`, `service_config`, and typed `unary` and `server_streaming` calls with the same retry configuration and five-second deadline. The grpcio server attached pushback to the second failing status in each case. For each RPC shape and both pushback values, the server alternated between failing every attempt and returning a protobuf reply containing "ok" on attempt five. The client decoded the successful reply and also required end-of-stream on a successful streaming call. [Public native client](native.rs) · [Eight cross-language observations](native-observations.jsonl)

All eight calls reached the official server exactly five times. Four returned `UNAVAILABLE` and four recovered. The arrivals after zero pushback were 1.76–2.03 ms apart. After 25 ms pushback they were 27.13–51.52 ms apart. Across all cases, subsequent ordinary gaps were 56.19–70.31 ms, then 204.69–252.51 ms, consistent with a restart from the 60 ms jittered base and a subsequent four-fold increase. These gaps include transport and scheduling time. The native client did not expose its selected internal timer values here.

At `1e5cf03`, the native client supplied no `grpc-previous-rpc-attempts` metadata on any observed attempt. The same grpcio server exposed absent, 1, 2, 3, 4 with its official client. A6 requires the client to send the number of preceding attempts on retries. [Exposed retry metadata](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L314-L318)

This capture used the patched tree based on `6a02108ebf9ce3220cdd173ca0d4320b33dde681` with production `pbrs-grpc/src/client/{retry,streaming,unary}.rs` SHA-256 prefixes `b20e03408110`, `fdc1dd1b5536`, and `97e7e72821a9`, respectively. The local build used the repository lockfile and the library already selected by the native policy retry integration test. Replay from the repository root using the wheel installed above.

```sh
evidence=docs/evidence/grpc-a6-pushback-20261207
python3 "$evidence/build_native.py" "$work/native"
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py" "$work/native"
```

With the transport at `5303c71`, the same grpcio server received
the A6 header exactly once on each retry in all eight calls. Each sequence
was absent, 1, 2, 3, 4. Four calls recovered on attempt five, and four
ended with their scripted `UNAVAILABLE`. The standalone Cargo consumer
uses the checkout's public API and verifies its registry dependencies
against the workspace lockfile.
[Post-fix wire observations](native-counts.jsonl) · [Official client against native server handlers](../grpc-a6-peer-metadata-20261207/README.md)

```sh
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py" --check-native-counts "$work/native"
```
