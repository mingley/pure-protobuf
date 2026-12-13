# Reading gRPC trailers after a deadline

**GF-07ad · client correctness · dev-loop.** [When are trailers safe to read?](../../service-config.md#can-i-read-trailers-after-the-deadline)

A server can send its last message and still finish with an error. The
native reader checks the deadline until it accepts a clean end. At that
point it retires the deadline. A later `trailers()` returns saved metadata.
This includes an end first observed by draining the response with `trailers()`.

## Same response from a grpcio server

The [loopback server](after_eof.py) checks one protobuf request and a short
deadline. It sends one reply, `x-terminal: kept`, `x-terminal-bin` containing
the bytes `00 01 ff` and OK. [Both Rust clients](after_eof.rs) use the same
generated pbrs messages. Tonic uses `protobuf_tonic::ProtobufCodec`.
Each client requests one second, verifies the reply and observes a clean
end within that second, waits another 1.05 seconds, then asks for trailers.

| Client | Server streaming | Bidirectional |
| --- | --- | --- |
| [`pbrs-grpc 0.1.3` source](https://github.com/mingley/pure-protobuf/commit/065dea442747afacab6c224c8f9ac1977c3082e1) | `DEADLINE_EXCEEDED` | `DEADLINE_EXCEEDED` |
| Native at `22f9f37` | `DEADLINE_EXCEEDED` | `DEADLINE_EXCEEDED` |
| Native at [`889de44`](https://github.com/mingley/pure-protobuf/commit/889de4461331bb476cea37496fd1ce871ec072a8) | Both fields intact | Both fields intact |
| Tonic 0.14.6 | Both fields intact | Both fields intact |

This compares the first [trailer lookup after EOF](https://github.com/hyperium/tonic/blob/6cb6056b5a748bc5a29bd48f4602dbc4e552bb7d/tonic/src/codec/decode.rs#L361-L379).
It leaves open how long each stack waits for an unread final status.
There is no timing or throughput comparison here.

## Check the deadline boundary locally

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status deadline::
cargo test --locked -p pbrs-grpc --test serving an_expired_deadline_is_never_a_clean_end_of_stream
```

The [native tests](../../../pbrs-grpc/tests/streaming_final_status/deadline.rs)
use paused Tokio time and an independent `h2` peer. On the earlier source
all four `after_` tests failed on the first lookup after expiry. The
decoder control passed on both revisions.

- **24 completion cases** cross the deadline after `message()` returns
  `Ok(None)` or `trailers()` succeeds. Both response shapes retain the
  metadata on two more lookups, with and without a retry policy on the
  target method. The next unary call probes [A6 throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L161-L167)
  on the same connection. A four-token credit permits a retry from either
  starting balance. Starting with two tokens and a one-token credit, the
  probe's first failure returns the balance to two. A duplicate credit
  would allow a retry. The peer saw only one attempt.
- **48 decoder cases** advance the clock inside a successful slice or
  owned-buffer decoder. The peer sends the message and OK together. With
  one second of decoding against a three-second limit all four shapes
  succeed. At four seconds, unary and client-streaming calls still finish
  successfully in this fixture. Server streaming and bidi deliver the
  message, then the next `message()` or `trailers()` reports
  `DEADLINE_EXCEEDED`. The next RPC retries from four tokens and stops
  from two. Those local timeouts leave the balance unchanged.

The decoder control concerns a status the reader has yet to consume.
[Expiry while logging an already selected peer status](../../service-config.md#can-logging-change-a-peer-error-into-a-timeout)
has separate tests. A preliminary check with grpc-go `dd51b1c90aaf` and
grpcio 1.84.0 delivered the reply and a clean end after a delayed decoder.
Those clients used real timers and a different peer. Matching the point at
which each stack consumes the final status remains open.

## Replay against Python gRPC

From a checkout containing this guide, use Bash, Rust 1.100.0, protoc 35.1
and CPython 3.12 with [grpcio 1.84.0](../grpc-a6-hedge-throttle-20261207/README.md#replay).
The local run used Linux x86-64. The example uses the existing `rpc-bench`
lockfile in a temporary tree. It needs no benchmark run or checkout change.

```bash
set -eo pipefail
rev=889de4461331bb476cea37496fd1ce871ec072a8
work=$(mktemp -d)
ev=docs/evidence/grpc-message-cancel
git archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto examples \
  protobuf-tonic pbrs-grpc rpc-bench vendor/google/conformance_fds.bin | tar -x -C "$work"
mkdir -p "$work/rpc-bench/examples"
cp "$ev/after_eof.rs" "$work/rpc-bench/examples/"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"
cargo build --locked --manifest-path "$work/rpc-bench/Cargo.toml" --example after_eof
python3.12 "$ev/after_eof.py" "$CARGO_TARGET_DIR/debug/examples/after_eof"
```

Expect four passes. To reproduce the original failure, rerun the block with
`rev=22f9f375a94453f95db43fd97ba4b9c82f1c0996`. Both native lookups should
fail with `DEADLINE_EXCEEDED` and both Tonic cases should pass.
The `0.1.3` release source at `rev=065dea442747afacab6c224c8f9ac1977c3082e1`
gave the same two failures. This used the source checkout and its lockfile.
