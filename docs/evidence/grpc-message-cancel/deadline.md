# Reading gRPC trailers after a deadline

**GF-07ad and GF-07ae · client correctness · dev-loop.** [When are trailers safe to read?](../../service-config.md#can-i-read-trailers-after-the-deadline)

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

## When the response ends in the initial headers

A server-streaming or bidirectional call can succeed without a message.
In this [trailers-only response](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md#responses),
the HTTP/2 header block carries `grpc-status: 0`, the custom fields and
`END_STREAM`. The client already has the result when it returns the
response. The `--empty` replay waits 1.05 seconds **before the first read**,
after receiving the headers within the one-second deadline. Native uses
`Channel::timeout`, Tonic uses `Request::set_timeout` and Python passes
`timeout=1`. The server checks that it received a short deadline. This
compares how the clients read an already completed call. It leaves the
timing of local cancellation on unfinished calls open.

| Client | First read in both RPC shapes | Where to read the two fields |
| --- | --- | --- |
| Native at `0.1.3` (release source `065dea4`) and `7cfefab` | `DEADLINE_EXCEEDED` | `response.metadata()` |
| Native at [`f980f45`](https://github.com/mingley/pure-protobuf/commit/f980f456a3e228e9853b955142d2d1541cf21c77) | `Ok(None)` | `response.metadata()`. Separate trailers are empty. |
| [Tonic 0.14.6](https://github.com/hyperium/tonic/blob/6cb6056b5a748bc5a29bd48f4602dbc4e552bb7d/tonic/src/client/grpc.rs#L338-L367) | `Ok(None)` | `response.metadata()`. No separate trailers. |
| Python grpcio 1.84.0 | End of iteration with OK | `trailing_metadata()`. Initial metadata is empty. |

The native client checks the clock when it accepts the final OK. If the
headers are only queued when time runs out, the call still times out.
If the clock crosses the deadline inside the logger after selection, the
accepted OK stands. Neither a later read nor an upload timer resetting
a still-open writer can change that result. Explicit cancellation before
the first read is checked separately. The observed metadata placement is
specific to each client API.

## Check the deadline boundary locally

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status deadline::
cargo test --locked -p pbrs-grpc --test streaming_final_status deadline::empty
cargo test --locked -p pbrs-grpc --test serving an_expired_deadline_is_never_a_clean_end_of_stream
```

The [native tests](../../../pbrs-grpc/tests/streaming_final_status/deadline.rs)
use paused Tokio time and an independent `h2` peer. The second command
selects just the ten empty-stream tests from the first.

- **48 empty response cases** check both first-read APIs before and after
  expiry, with both retry scopes and the three balances below. Repeated
  reads leave one success credit. Another 15 cases cover cancellation,
  an open upload, missing or queued headers, an inline logger and unread
  messages including an initial OK on a non-200 response.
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

On `22f9f37` all four `after_` tests failed on the first lookup after
expiry. The decoder control passed before and after that fix. On
`7cfefab` seven of the ten `empty_` tests failed. All 15 deadline tests
passed on `f980f45`.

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
rev=f980f456a3e228e9853b955142d2d1541cf21c77
work=$(mktemp -d)
ev=docs/evidence/grpc-message-cancel
git archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto examples \
  protobuf-tonic pbrs-grpc rpc-bench vendor/google/conformance_fds.bin | tar -x -C "$work"
mkdir -p "$work/rpc-bench/examples"
cp "$ev/after_eof.rs" "$work/rpc-bench/examples/"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"
cargo build --locked --manifest-path "$work/rpc-bench/Cargo.toml" --example after_eof
client="$CARGO_TARGET_DIR/debug/examples/after_eof"
python3.12 "$ev/after_eof.py" "$client"
python3.12 "$ev/after_eof.py" "$client" --empty
```

Expect four passes for the body and six for the empty stream. Change
`rev` to `7cfefabcc02d29fe03a4e02146f5b647e2c69b38` to reproduce the two native
`--empty` failures. For the earlier body failure, use
`rev=22f9f375a94453f95db43fd97ba4b9c82f1c0996` or the `0.1.3` release
source at `rev=065dea442747afacab6c224c8f9ac1977c3082e1`. Both Tonic
lookups pass. The first Python command exits nonzero on the native
failures. Omit that line to check the empty case on the release source.
Both native calls also returned `DEADLINE_EXCEEDED` there.

## Cost of the response timer

The native client no longer allocates a read timer for an already
completed response. This [allocation probe](read_allocations.rs) uses the
same grpcio server on loopback. It creates a channel per case, warms it
with 32 RPCs and counts 128 more. The [meter](../reflection-person-20261207/pool-reuse/meter.rs)
runs in the single-threaded Rust client, from building a request through
reading the clean end. The server runs in another process. There is no
deliberate read delay in this check.

Per-RPC medians on `7cfefab` and `f980f45`, in that order, with the
development profile and debug info disabled. Timed calls have a
one-second deadline. All three runs per revision gave the same medians.

| RPC | Replies | Deadline | Allocation requests | Bytes requested |
| --- | ---: | --- | ---: | ---: |
| Server streaming | 0 | Yes | 17 → 16 | 6,317 → 6,205 |
| Bidirectional | 0 | Yes | 20 → 19 | 9,397 → 9,285 |
| Server streaming | 1 | Yes | 20 → 20 | 6,549 → 6,549 |
| Bidirectional | 1 | Yes | 23 → 23 | 9,629 → 9,629 |
| Server streaming | 0 | No | 10 → 10 | 4,859 → 4,859 |
| Bidirectional | 0 | No | 12 → 12 | 6,867 → 6,867 |
| Server streaming | 1 | No | 13 → 13 | 5,091 → 5,091 |
| Bidirectional | 1 | No | 15 → 15 | 7,099 → 7,099 |

Only the two timed empty cases saved an allocation and 112 requested
bytes. Individual calls can include transport bookkeeping. This dev-loop
check excludes channel setup. It does not measure retained memory, CPU
time, throughput, latency or relative speed against Tonic.

Run from the same checkout. The script prints per-run medians and saves
one CSV per run. Each row records bidirectional, body present, deadline
enabled, call index, allocation requests, requested bytes and released
bytes. Keep the files to inspect individual calls.

```bash
set -eo pipefail
ev=docs/evidence/grpc-message-cancel
out=$(mktemp -d)
echo "$out"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/target}"
for rev in 7cfefabcc02d29fe03a4e02146f5b647e2c69b38 f980f456a3e228e9853b955142d2d1541cf21c77
do
  work="$out/$rev"
  echo "$rev"
  mkdir -p "$work/rpc-bench/examples/support"
  git archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto examples \
    protobuf-tonic pbrs-grpc rpc-bench vendor/google/conformance_fds.bin | tar -x -C "$work"
  cp "$ev/read_allocations.rs" "$work/rpc-bench/examples/"
  cp docs/evidence/reflection-person-20261207/pool-reuse/meter.rs "$work/rpc-bench/examples/support/"
  cargo build --locked --manifest-path "$work/rpc-bench/Cargo.toml" --example read_allocations
  for run in 1 2 3
  do
    python3.12 "$ev/after_eof.py" "$CARGO_TARGET_DIR/debug/examples/read_allocations" \
      --allocations > "$work/$run.csv"
  done
done
```
