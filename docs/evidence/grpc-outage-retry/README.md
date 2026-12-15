# How many retries reach a failing service?

**39 attempts with throttling, 96 without it** for the same 32 failed unary
calls. The native Rust client, grpc-go and grpcio agreed in all three repeats
with either delay policy. The difference comes from enabling the existing
[shared retry budget](../../service-config.md#8-throttling).

Dev-loop · Dec 15, 2026 · [Test and capture at `146c02f`](https://github.com/mingley/pure-protobuf/commit/146c02f92f0a55307e402bf0622b6163542f8234) · Runtime `d8d6dbb` · [Recorded calls](outage.json.gz)

## Four waves and recovery

Each wave starts eight calls on one channel. The server holds the first
attempts until all eight handlers are active, then returns trailers-only
`UNAVAILABLE` on every attempt. All calls finish before the next wave.
The policy allows three attempts per call, with initial and maximum backoff
of 25 ms and a multiplier of two. We also ran it with
[server pushback](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L201-L210)
of exactly 25 ms on each failure.

| Retry throttling | Starts per outage wave | Starts including 13 recovery calls | Request protobuf bytes | HTTP/2 DATA bytes sent / received |
| --- | --- | ---: | ---: | ---: |
| Off | 24, 24, 24, 24 | 111 | 444 | 999 / 117 |
| 16 tokens, 1 per success | 15, 8, 8, 8 | 53 | 212 | 477 / 108 |

The last three columns cover **all 45 calls**. Each request and successful
reply carries four protobuf bytes plus five bytes of gRPC framing. Failed
attempts have no reply body.

With [A6 throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L148-L193),
the first seven failures leave more than eight tokens. The eighth brings
the balance to half, stopping additional retries. First attempts continue.
By the end of the outage the bucket is empty. We then send these calls in order.

1. Calls 32–39 succeed, restoring eight tokens.
2. Probe 40 fails once. Seven tokens remain, so the caller sees `UNAVAILABLE`.
3. Calls 41–43 succeed, restoring the balance to ten.
4. Probe 44 fails once. Nine tokens remain, so the retry goes through and succeeds.

With throttling off, both probes retry and succeed. The native client's
`retry_stats()` reported 66 policy retries and zero throttled calls with
throttling off, compared with eight retries and 33 throttled calls with it on.
There were no hedges or transparent retries.

## Did retries arrive together?

Fixed pushback grouped the retries more tightly in this setup. Each pair
shows **jittered backoff / fixed pushback**, in milliseconds. Values are
medians of three runs per client and policy.

| Client | Throttling | First retry arrival spread | Recovery sequence |
| --- | --- | ---: | ---: |
| pbrs-grpc | Off | 8.51 / 1.39 | 60.80 / 61.66 |
| grpc-go | Off | 6.61 / 1.19 | 58.50 / 56.47 |
| grpcio | Off | 6.94 / 1.42 | 63.25 / 63.44 |
| pbrs-grpc | On | 7.90 / 1.01 | 33.17 / 34.35 |
| grpc-go | On | 7.48 / 1.09 | 35.23 / 35.29 |
| grpcio | On | 8.04 / 0.88 | 32.65 / 34.31 |

Spread runs from the earliest to the latest **first retry** in wave one
(eight retries with throttling off, seven with it on). Recovery runs from
handler entry for call 32 to handler entry for the successful retry of
probe 44. It includes the extra retry on probe 40 when throttling is off.
The replay also reports the shortest and longest gaps between a failed
handler exiting and its retry entering during the outage. Scheduling and
the relay affect these times. They do not establish client latency or capacity.

## What the checks cover

[The driver](outage.py) rotates client order and reverses policy order on
the middle repeat. Each run uses a fresh grpcio server and one plaintext
loopback connection. Across 36 runs, all 1,620 calls reached a handler.
We saw 2,952 handler starts. The barrier and worker count constrain the peak
to eight. Attempts for the same call never overlapped. The checks compare
caller results, `grpc-previous-rpc-attempts` (absent, `1`, `2`), handler
intervals, request counts and DATA bytes.

A TCP relay counts both directions, including the HTTP/2 preface, headers,
control traffic and any forwarded teardown bytes. It checks matching stream
IDs and END_STREAM in both directions before saving totals. The report's
up/down columns exclude TCP and IP overhead. A follow-up should keep
traffic flowing across multiple channels and count calls that queue, expire
or fail admission before reaching the server. These synchronized waves
cannot answer that question.

## Replay

From the repository root, use Python 3.10 or newer with assertions enabled.
The saved capture needs only the standard library.

```sh
python3 -B docs/evidence/grpc-outage-retry/outage.py
python3 -B docs/evidence/grpc-outage-retry/test_outage.py
```

For a live run, we used Linux x86-64, Rust 1.100.0, protoc 35.1, Go 1.27.4,
[grpc-go `dd51b1c90aaf`](../grpc-a2-dns-20261208/go.mod), CPython 3.12.14
and grpcio 1.84.0 with typing-extensions 4.16.0. The [Rust consumer](native.rs)
uses `Channel::unary`,
the [Go consumer](peer.go) uses `ClientConn.Invoke` and Python uses
`unary_unary`. The grpcio wheel hash below is for CPython 3.12 on Linux x86-64.
Run from the same checkout as the [policy helper](../grpc-a6-stream-throttle-20261207/oracle.py).

```sh
ev="$PWD/docs/evidence/grpc-outage-retry"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
echo 'grpcio==1.84.0 --hash=sha256:b44f0a0fc7bc6677d38cc80bca1a32814ce6c8f200fb8b3c1a61c9d77eaefbf3' > "$work/requirements.txt"
echo 'typing-extensions==4.16.0 --hash=sha256:481caa481374e813c1b176ada14e97f1f67a4539ce9cfeb3f350d78d6370c2e8' >> "$work/requirements.txt"
python3.12 -m pip install --only-binary=:all: --require-hashes -r "$work/requirements.txt" --target "$work/wheel"
export PYTHONPATH="$work/wheel"
python3.12 -B docs/evidence/grpc-a6-pushback-20261207/build_native.py --source "$ev/native.rs" "$work/native"
(cd docs/evidence/grpc-a2-dns-20261208 && go build -mod=readonly -o "$work/go-client" "$ev/peer.go")
python3.12 -B "$ev/outage.py" --capture "$work/native" "$work/go-client" "$work/live.gz"
python3.12 -B "$ev/outage.py" --control "$work/native" "$work/go-client"
```

The control lowers `maxTokens` to 12. All three clients made 13 attempts in
the first wave and retried probe 40 successfully. The 16-token checks
rejected each changed result.
