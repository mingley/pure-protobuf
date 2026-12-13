# Cancelling a call inside a response decoder

**GF-07ab and GF-07ac · native Rust client · dev-loop.** See [what callers can rely
on](../../service-config.md#what-if-i-cancel-during-response-decoding)
and the [test through `Channel`](../../../pbrs-grpc/tests/streaming_final_status.rs).

## Reproduce the failure and fix

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status decoder_cancel
cargo test --locked -p pbrs-grpc --test telemetry peer_expiry::throttle
cargo test --locked -p pbrs-grpc --lib rpc_cancel::
```

An independent `h2` peer sends a reply and an OK trailer. During the
synchronous decode, a custom codec cancels the target call, then returns
a message or an `INVALID_ARGUMENT` status from **another RPC**. That status
carries negative retry pushback. The code under test cannot poll the
cancellation waiter again until the decoder returns.

On [the previous runtime](https://github.com/mingley/pure-protobuf/commit/93061992adec57f6695346632d82168f22e95f65),
unary and client-streaming calls could return the other RPC's error.
Server-streaming and bidi already checked the signal after polling.
[The fix](https://github.com/mingley/pure-protobuf/commit/d5914f32a413d42d3ba2845b21719442bb3fc70f)
checks the same signal immediately after borrowed and owned decoding.
The logger also reads that signal, even while cancellation is waiting
for the registry lock. A sender failure can still log a `Cancel` without
setting the caller's flag. A peer trailer selected before its logging
callback keeps the [existing precedence](README.md#check-the-next-call).

## What the next call proves

The four policy tests exercise 72 combinations. Each call shape runs
three decoder actions at two token balances, using a borrowed slice,
an owned payload, and an owned payload with binary logging.

| Decoder action | Expected client result | Logged cancellation |
| --- | --- | --- |
| Forward the foreign error | `INVALID_ARGUMENT` with the original pushback | No caller cancellation |
| Cancel and forward that error | `CANCELLED` without pushback | One `Cancel`, no `ServerTrailer` |
| Cancel and return a valid message | `CANCELLED` without pushback | One `Cancel`, no `ServerTrailer` |

The next unary call gets `UNAVAILABLE`. With four tokens it can retry
once. An incorrect debit on the target would put the probe at the
two-token cutoff after that failure. Starting at two tokens, a mistaken
success credit would refill the bucket and allow an extra attempt.
The tests check both the client's retry counter and the peer's request
count. See [A6 retry throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L161-L167).

Eight direct cases also check the two single-response call shapes
without a retry policy, with and without a deadline, and with both
decoder outcomes after cancellation. These initial tests close the sender
before the first poll. Standard gRPC interop tests do not invoke this
custom Rust decoder.

## When a write is still pending

**GF-07ac · native Rust client · dev-loop.** [What to do when a send fails](../../service-config.md#why-did-a-blocked-send-return-cancelled)
and [the live upload tests](../../../pbrs-grpc/tests/streaming_final_status/live_upload.rs)
cover client-streaming and bidi calls.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status live_upload::
```

The peer reads part of a request with a 128 KiB name and withholds
receive credit. The client fills its one-slot queue, then polls a third
write and checks that it is pending. Only then does the peer reply.
It keeps trailers open. The decoder checks that the sender is open and
that outbound bytes are still charged.

Each shape runs with and without a retry policy on the upload. The probe
always has a retry policy. Two starting balances, two payload paths and
the three decoder actions above give **48 cases**. The tests check
`CallHandle::is_cancelled()` independently of the write error.

| Observation | Forward another RPC's error | Cancel, then return an error or a message |
| --- | --- | --- |
| Call or current read | `INVALID_ARGUMENT` with pushback | `CANCELLED` without pushback |
| Waiting write | `CANCELLED` | `CANCELLED` |
| HTTP/2 reset observed by the peer | `CANCEL` | `CANCEL` |

The tests keep the bidi response alive until the sender closes, the
peer sees the reset and the client's byte charges and live permit count
reach zero. A second read returns `Ok(None)`. Dropping the response then
releases the one RPC slot for the [retry probe](#what-the-next-call-proves).
No target was replayed. The probe retried once from a full budget and
stopped after its first failure from a half-full budget.

With the [same test files](https://github.com/mingley/pure-protobuf/commit/3c60db6c0eda54777822c06526b2ce9591c9278f)
on `9306199`, both client-streaming tests returned `INVALID_ARGUMENT`
after cancellation and both bidi controls passed. All four passed on
the runtime from `d5914f3`. This comparison uses the independent Rust
`h2` peer in memory. It checks cleanup and retry accounting. End-to-end
speed and cross-SDK parity require separate tests.

To reproduce the two expected failures without changing your checkout,
run the following from the repository root. The last command should
fail on `CancelThenForwardError` in both client-streaming tests.

```sh
old=$(mktemp -d)
git archive 93061992adec57f6695346632d82168f22e95f65 \
  Cargo.toml Cargo.lock README.md build.rs src examples protobuf-tonic \
  pbrs-grpc vendor/google/conformance_fds.bin | tar -x -C "$old"
git archive 3c60db6c0eda54777822c06526b2ce9591c9278f \
  pbrs-grpc/tests/streaming_final_status.rs \
  pbrs-grpc/tests/streaming_final_status/live_upload.rs | tar -x -C "$old"
(cd "$old" && cargo test --locked -p pbrs-grpc --test streaming_final_status live_upload::)
```

## Replay both source revisions

For the original GF-07ab tests, use a checkout containing `9306199`
and `d5914f3`. The script prints its temporary directory, builds the
revisions separately and runs the same five decoder tests on each. The
earlier build must fail the unary, client-streaming and direct tests.
The fixed build must pass all five.

```sh
bash docs/evidence/grpc-message-cancel/replay.sh decoder
```

The [call construction probe](README.md#check-the-cost-of-creating-a-call)
uses an unlogged generated client with Rust 1.100.0 on x86-64 Linux.
The reader reuses its message limits and borrows the wire settings and
cancellation signal. The following counts are per unpolled call.

| Call shape | Allocations before / after | Requested bytes before / after |
| --- | ---: | ---: |
| Unary | 1 / 1 | 5,768 / 5,680 |
| Server-streaming | 1 / 1 | 3,240 / 3,232 |
| Client-streaming | 3 / 3 | 4,928 / 4,888 |
| Bidirectional | 3 / 3 | 5,016 / 5,008 |

Future layout depends on compiler and build profile. This probe excludes
decoding, logging, network I/O and server work. It cannot establish
throughput, latency, CPU use or a speedup over Tonic.
