# Did the server reject the call or did the client timer fire?

If your [retry policy](../../service-config.md#62-deadline-budget-rt-03) uses
`perAttemptRecvTimeout` with `"retryableStatusCodes": []`, a prompt
`DEADLINE_EXCEEDED` from the server should reach you after one send.
Explicitly listing that code allows a retry before commitment. Use this only
when sending the same request twice is safe.

## What the server saw

The [loopback probe](probe.py) starts a fresh grpcio 1.84.0 server for each
unary call. The first attempt returns trailers-only `DEADLINE_EXCEEDED` with
the same message as a local timeout (`deadline exceeded`). A second attempt
would succeed. The server checks the protobuf bytes on every attempt and
records `grpc-previous-rpc-attempts`. The client has a 1 s attempt limit,
a 3 s overall timeout, 5 ms configured backoff and two attempts in total.

| Client | Empty list | Explicitly listed `DEADLINE_EXCEEDED` |
| --- | --- | --- |
| [Native at `74cf5e1`](native-before.jsonl) | 2 sends, OK | 2 sends, OK |
| [Native with GF-07j](native-after.jsonl) | 1 send, DEADLINE_EXCEEDED | 2 sends, OK |
| [grpcio 1.84.0 with extension enabled](grpcio-enabled.jsonl) | 1 send, DEADLINE_EXCEEDED | 2 sends, OK |

Each row reproduced three times. The first request had no previous-attempt
header. Every retry carried `1`. The grpcio client used
`grpc.experimental.enable_hedging=1` to enable the timeout-only extension.
The policy used sequential retries. The [earlier controls](../grpc-a6-timeout-only-20261207/README.md)
cover base A6 validation, SDK differences and an actual stall.

Native [public tests](../../../pbrs-grpc/tests/policy_retry.rs) also exercise
server-streaming before commitment. Both shapes preserve the peer error and
message with an empty list. Listing the code increments `policy_retries` once
per call. Both cases leave `per_attempt_timeouts` at zero and emit no
lifecycle cancellation. A separate unit test checks delayed processing of a
peer error with empty metadata after the attempt deadline. The slow-response
controls still record a real timeout retry.

## Replay

Run from the repository root at the revision containing this change.
The check used Linux x86-64, Rust 1.100.0, protoc 35.1 and CPython 3.12.
Use the [pinned grpcio wheel](../grpc-a6-hedge-throttle-20261207/README.md#replay).
The [native driver](../grpc-a6-status-codes-20261207/native.rs) uses
`Channel::service_config` and `Channel::unary`.

```sh
set -eu
repo=$PWD
work=$(mktemp -d)
ev=$repo/docs/evidence/grpc-peer-deadline-20261212
driver=$repo/docs/evidence/grpc-a6-status-codes-20261207/native.rs
build=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
sha256sum -c "$ev/candidate-source.sha256"
cargo test --locked -p pbrs-grpc --lib --test policy_retry peer_deadline
cargo test --locked -p pbrs-grpc --test policy_retry timeout
mkdir "$work/base"
git archive 74cf5e17b96faac19f5c5f72a4a9a9bd2f7f2959 -- . ':(exclude)docs/evidence' | tar -x -C "$work/base"
(cd "$work/base" && python3 -B "$build" --source "$driver" "$work/native-before")
python3 -B "$build" --source "$driver" "$work/native-after"
for client in "$work/native-before" "$work/native-after" grpcio-enabled; do
    label=$(basename "$client")
    python3 -B "$ev/probe.py" "$client" > "$work/$label.jsonl"
    diff -u "$ev/$label.jsonl" "$work/$label.jsonl"
done
```

This check covers retry decisions and lifecycle signals before commitment.
Post-commit events, binary logs, uploads, hedging and performance require
separate checks.
