# Can one large request affect retries on the next call?

Yes, if both calls share a channel with `retryThrottling` enabled. A request
can fit the [send limits](../../service-config.md#63-replay-byte-budget-rt-06)
and still be too large to keep for a second attempt. The native client
sends it once. If the server immediately rejects it with a listed status,
negative pushback or both, that failure costs one token. A request rejected
locally before dispatch costs none.

## What the server saw

The [probe](probe.py) starts a fresh grpcio 1.84.0 server for each case.
The [native client](native.rs) and grpcio client each make two calls on one
channel. First they send a **4 MiB + 1 byte** protobuf request using unary
or server-streaming. The server returns a trailers-only error. Then they
send a three-byte unary request that always receives `UNAVAILABLE`. The
server checks every payload and records `grpc-previous-rpc-attempts`.
Each large call arrived exactly once and returned the scripted status.

The table counts **sends of the second call**, including its first attempt.
Both RPC shapes gave the same results in three runs per client.

| First response | Replay limit | [Native at `6430407`](native-before.jsonl) | [Native with GF-07k](native-after.jsonl) | [grpcio 1.84.0](grpcio.jsonl) |
| --- | --- | ---: | ---: | ---: |
| `UNAVAILABLE` | 4 MiB | 3 | 2 | 3 |
| `INVALID_ARGUMENT` with `-1` pushback | 4 MiB | 3 | 2 | 3 |
| `INVALID_ARGUMENT` alone | 4 MiB | 3 | 3 | 3 |
| `UNAVAILABLE` with `-1` pushback | 4 MiB | 3 | 2 | 3 |
| `UNAVAILABLE` with `-1` pushback | 8 MiB | 2 | 2 | 2 |

The [policy](../grpc-a6-stream-throttle-20261207/oracle.py) allows three
attempts and lists only `UNAVAILABLE`. The bucket starts with six tokens.
After one debit it has five. The next call's first failure leaves four,
so it retries. Its second failure leaves three, exactly half, so it stops.
With zero initial debits the probe sends three times. With two it sends once.

The native client uses its default 4 MiB replay cap for unlimited outbound
encoding. The last row sets `max_encoding_message_size` to 8 MiB. grpcio
uses `grpc.per_rpc_retry_buffer_size` of 4 or 8 MiB and
`grpc.retry_buffer_size` of 16 MiB. These settings control different
implementations. The server accepts the same uncompressed payload in all cases.

The [native contract](../../service-config.md#8-throttling) applies the
[A6 failure criteria](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L181-L193)
even when replay storage runs out. grpcio allowed more sends in that case.
The observations establish a difference in behavior without identifying
how grpcio accounts for the failure internally.

The [Rust tests](../../../pbrs-grpc/tests/policy_retry.rs) also cover a small
request that grows past the cap during gzip compression. They check byte
permit release and retry counters. A separate control rejects an oversized
request before dispatch. These checks cover sequential calls before ordinary
response headers. Concurrent recovery and post-commit outcomes need separate tests.

## Replay

Run from the repository root at the revision containing GF-07k. The local
check used Linux x86-64, Rust 1.100.0, protoc 35.1, CPython 3.12 and the
[pinned grpcio wheel](../grpc-a6-hedge-throttle-20261207/README.md#replay).
The checkout needs the base commit below.

```sh
set -eu
repo=$PWD
work=$(mktemp -d)
ev=$repo/docs/evidence/grpc-replay-throttle-20261212
build=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
sha256sum -c "$ev/candidate-source.sha256"
cargo test --locked -p pbrs-grpc --lib --test policy_retry replay_overflow
cargo test --locked -p pbrs-grpc --test policy_retry oversized_policy_request
mkdir "$work/base"
git archive 6430407d65ad3441700ff0342276bb044d2f62a5 -- . ':(exclude)docs/evidence' | tar -x -C "$work/base"
(cd "$work/base" && python3 -B "$build" --source "$ev/native.rs" "$work/native-before")
python3 -B "$build" --source "$ev/native.rs" "$work/native-after"
for client in "$work/native-before" "$work/native-after" grpcio; do
    label=$(basename "$client")
    python3 -B "$ev/probe.py" "$client" > "$work/$label.jsonl"
    diff -u "$ev/$label.jsonl" "$work/$label.jsonl"
done
```
