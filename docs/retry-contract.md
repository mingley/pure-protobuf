# gRPC Retry Safety & Commitment Boundaries Contract

Transparent retry requires proof that the server application never processed
the request. Once an attempt enters `BodyStarted`, an ambiguous connection
failure cannot be retried transparently. An explicit service-config policy
may allow re-execution; the application must make that safe.

This contract defines the implementation states and evidence needed to enforce
that distinction. For application setup, start with the
[gRPC guide](grpc.md) and [service-config contract](service-config.md).

**Task:** RT-01 ("Specify and reproduce retry commitment boundaries")  
**Pinned Standards:** gRFC A6 (Client-side retry support in gRPC) at `grpc/proposal@6342be729b96478a2897ceb208a8cddcd832a17b` (per [plan pins](plan/README.md)), RFC 7540 / RFC 9113 (HTTP/2)  
**Work Package:** RT Lane (Reliability & Retry Correctness), Wave 0  
**Test Harness:** `pbrs-grpc/tests/retry_safety.rs`  

---

## 1. Overview and Problem Statement

gRPC has two retry mechanisms:

1. **Policy-based retries (service config):** per-method retries for methods
   that are explicitly idempotent or retry-safe. The policy bounds attempts
   and hedging, and it names retryable gRPC status codes such as
   `UNAVAILABLE`.
2. **Transparent retries:** automatic transport-kernel retries that need no
   user configuration. They are permitted **only when the client can prove that
   server application logic never saw or processed the request**.

The central hazard is **ambiguous connection loss**. If an HTTP/2 connection
or TCP socket drops after request bytes were sent, no response does **not**
mean no execution. The server may already have processed the request,
committed database mutations, charged a customer, or triggered external side
effects.

Before RT-01, the `pbrs-grpc` client kernel treated "transport connection
died" as "safe to transparently retry." This page defines that boundary,
records the baseline bug, maps gRFC A6 commitment rules, and describes the
transport-evidence replay rules for RT-02.

## 1b. Shipped policy engine (unary)

`Channel::service_config` attaches the A6 document.
`ServiceConfig::parse` validates it eagerly per A21. Unary calls resolve the
method entry, then apply the configured policy. Both status-code sets accept
JSON integers and case-insensitive names. Some official clients require the
uppercase name even when the selected gRFC permits either form.
[64 config and attempt observations across native, grpcio and grpc-java](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-status-codes-20261207/README.md)

- `retryPolicy` retries a failed attempt while attempts remain, the status code
  is in `retryableStatusCodes`, throttling allows it, and no `DoNotRetry`
  pushback arrived. Backoff is jittered exponential. A `Delay` pushback
  supplies the delay before the next attempt. After any accepted delay,
  including zero, the next ordinary retry starts at `initialBackoff`.
  The total number of allowed attempts stays capped by `maxAttempts`.
  [A6 server pushback](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L203-L209) · [Official grpcio and native client observations](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-pushback-20261207/README.md)
  In a valid parsed gRPC status block, negative,
  unparseable, non-ASCII, out-of-range, redundant-leading-zero, or repeated
  pushback values stop further retries per the pinned A6 wire syntax (`0` or
  `[1-9][0-9]*`).
- `perAttemptRecvTimeout` bounds each attempt. When it expires, the attempt
  can retry regardless of the status list. Use an explicit empty list to retry
  only on timer expiry. A prompt peer error then returns after one attempt,
  even if the server reports [`DEADLINE_EXCEEDED`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-peer-deadline-20261212/README.md).
  [Native, grpcio and grpc-java behavior](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-timeout-only-20261207/README.md)
- `hedgingPolicy` sends duplicate unary attempts. Ordinary initial response
  headers commit the hedge race to that attempt and cancel in-flight sibling
  attempts with `RST_STREAM(CANCEL)`; otherwise the first completed `OK` or
  fatal status wins, guarded by a single atomic winner claim, and an exhausted
  race fails with the last non-fatal error. When attempts remain and throttling
  permits, each non-fatal response without pushback advances the next send
  immediately. Non-negative pushback schedules the next send after that delay;
  a later in-flight response can replace the schedule. Once processed,
  `DoNotRetry` stops new policy hedges; already-started attempts can complete
  or transparently redial under the existing limits. The coordinator polls
  cancellation and the overall deadline before admitting a pending hedge.
  While a send waits for throttling, it also listens for completed outcomes.
  An outcome ready when polled takes priority over admission.
- Sequential unary and server-streaming calls debit `retryThrottling`
  for a qualifying trailers-only failure even on the last attempt or when
  [the request exceeds replay storage](service-config.md#63-replay-byte-budget-rt-06).
  After ordinary response headers, a sequential unary call cannot replay.
  A qualifying error returned by its peer still costs one token. If the
  client instead returns a local cancellation while [logging a response
  message](service-config.md#what-if-i-cancel-while-the-client-logs-a-response-message),
  the balance stays unchanged. Local decoding errors earn no credit or debit.
  Ordinary fatal application statuses leave the bucket alone.
  An explicit refusal to retry costs one token. A retry requires more
  than half the capacity after this debit. Unary success refunds the
  configured ratio.
  [A6 throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#throttling-retry-attempts-and-hedged-rpcs) · [Official peer comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-throttle-20261207/README.md)
- A unary hedge debits the original call's bucket as each qualifying attempt
  finishes. Reaching half the capacity suppresses new sends. Already-sent
  attempts can still win the call. A successful winner refunds the configured
  ratio once. Cancelling a losing sibling costs no token. The native client
  and grpc-java both sent two attempts and then one on consecutive calls with
  four tokens and immediate `UNAVAILABLE` responses.
  [Attempt counts and differences after commitment](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-hedge-throttle-20261207/README.md)
- Transparent retry runs first, is at most once per attempt, requires proof
  of non-execution before response commitment, and does not consume a policy
  attempt. Each hedged attempt retains its own response commitment when
  deciding whether to redial, and ordinary initial response headers commit the
  entire hedge race as described above.

Policy retry replays the already encoded request frame. It does not
re-serialize the request, and it does not exceed the method's caps.

Server-streaming policy retry replays from already buffered request bytes with
the same unary decision helper. Ordinary initial response headers commit the
attempt before any response message; valid non-OK gRPC trailers-only failures
can remain eligible for policy retry. Streaming tests cover both accept shapes:

- trailers-only failures take the retry path;
- stream-created-then-cancelled matches the explicit
  streaming-transport-cancel verdict.

Native client-streaming and bidirectional calls can replay a bounded
prefix and resume a live sender.
The channel counts these calls with a status-based retry
policy, plus all unary and server-streaming calls, in
[`RetryStats`](../pbrs-grpc/src/client/retry.rs). Read the counters with
`Channel::retry_stats`.
[Streaming request accounting](#streaming-request-accounting)

When the coordinator selects a panicking hedged attempt before cancellation,
the deadline, or another terminal outcome, it propagates that panic to the call
future. Dropping a pending call aborts its remaining attempt tasks.

When a hedged stream's accounting starts successfully, it retains the socket
entry and records an end on completion, cancellation, or unwinding, even if
the socket unregisters in the meantime. If the socket entry is already missing
at lookup, neither start nor end is recorded. An unregistered socket is no
longer queryable; a surviving parent subchannel can still receive the end count.

Pre-commit server-streaming failures use the unary debit rules. Once a
response commits the call, a valid trailers-only OK earns credit immediately.
For a stream with a body, reading to clean completion credits the original
bucket exactly once. A qualifying peer failure read from final trailers
debits once and never replays the call. Dropping a stream, cancelling a read,
or encountering a local decoding error leaves the balance alone.
[Server-streaming cases and peer differences](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-stream-throttle-20261207/README.md)

### Streaming request accounting

A method retry policy can resend buffered request messages after a
retryable trailers-only failure. Use idempotent handlers or deduplication
because the server may process every message again. The client preserves
the encoded bytes and order. Ordinary headers, incomplete storage or
negative pushback stop replay. Client-streaming and bidirectional calls
can retry before the sender closes. A completed client-streaming response
can also end a call while a write is waiting for HTTP/2 credit. Always
check the call result, including when a pending write returns `Cancelled`.
[Buffer limits](service-config.md#63-replay-byte-budget-rt-06) ·
[Upload replay, with closed and live inputs](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-closed-upload-replay-20261207/README.md)

For a live request, the failed writer exits before the replacement takes
the same receiver.
The replacement sends the saved envelopes, then any messages taken out
of the queue but still awaiting encoding, then new input. Each new
envelope counts toward the original replay limits. No send permit or
stream is held during backoff. On a bidirectional call, ordinary headers
allow the response stream to deliver replies while the client keeps sending.

Another call on the same channel can still send while the first waits,
even if the first holds all the replay space. A qualifying peer rejection
costs one token even when the request cannot be saved. Interrupting the
wait frees storage without refunding that failure.
[Follow the shared budget through cancellation, expiry and recovery](service-config.md#two-uploads-and-recovery)

A request closed before the first poll uses the preclosed path and
still needs a successful request half-close for bidirectional replay.
A local producer failure observed by the writer or at the front of the
queue after backoff stops the retry. The application still needs to read
the final status even if its last write succeeded.
[Bidirectional example and peer comparison](service-config.md#when-a-bidirectional-call-fails)

Client-streaming credits a successful call once after the peer supplies the
required response message and OK status. Bidirectional calls credit a valid
trailers-only OK immediately. With a response body, reading to its successful
end earns the credit. An open or abandoned response stream earns none.

A retryable status, a configured nonfatal hedging status, or an explicit
refusal to retry from the upload target costs one token. A refusal also
counts on a method without a retry policy. A caller can forward another
RPC's error through `StreamSender::fail`. The returned status preserves
its metadata, pushback and transport cause. That input failure, local codec
errors, caller cancellation and local deadline expiry leave the target
bucket unchanged. The same rule holds when a [response decoder returns
another call's error](service-config.md#what-if-i-cancel-during-response-decoding),
even if that error contains negative pushback.

When a native server forwards a wire-backed response
stream directly from an upstream bidirectional or server-streaming call,
draining the forwarded stream also settles the upstream budget. [Wire regressions](../pbrs-grpc/tests/streaming_final_status.rs) · [24 cases against two official clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-request-stream-throttle-20261207/README.md)

---

### Previous RPC attempts

The native client omits `grpc-previous-rpc-attempts` on the first policy
attempt. Each subsequent sequential retry or unary hedge sends the number
of preceding policy attempts as a decimal integer. A transparent
replacement carries the same number as the attempt it replaces. A new
logical call starts again with the header absent.

Native server handlers and interceptors can read the received count with
`metadata().previous_rpc_attempts()`. The accessor accepts one unsigned
decimal header that fits in a `u32`. It returns `None` for an absent,
duplicate or malformed field. Applications can use the peer-reported value
for diagnostics. [A6 exposed retry metadata](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#exposed-retry-metadata) · [HTTP/2 assertions](../pbrs-grpc/tests/policy_retry.rs) · [Official client to native handler](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-peer-metadata-20261207/README.md) · [Native client to official server](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-pushback-20261207/README.md#native-client-against-the-official-server)

## 2. Call and Attempt Lifecycle State Machine

Sequential unary and server-streaming attempts move through these lifecycle
states. The hedging limitations above still apply.

```
       [ Client Initiates RPC ]
                  │
                  ▼
              (Queued) ───[ Connection-attempt failure ]───► [ Transparent retry may be eligible ]
                  │
                  ▼ (Stream admitted; request HEADERS queued)
            (HeadersSent) ───[ REFUSED_STREAM / GOAWAY last < id ]───► [ Transparent Retry Safe ]
                  │
                  ▼ (Enter request-body send phase)
            (BodyStarted) ───[ Ambiguous connection loss ]───► [ No transparent retry ]
                  │  └──[ Explicit non-processing evidence ]──► [ Transparent retry may be eligible ]
                  │
                  ▼ (Client receives ordinary initial response HEADERS)
         (ResponseCommitted) ───[ Stream error / Conn drop ]───► [ No automatic retry ]
                  │
                  ▼ (Receive DATA & trailers)
          (TrailersReceived) ───► [ Terminal State ]
```

### State Definitions

1. **`Queued`:**
   - The RPC exists and waits for channel readiness, connection establishment,
     Transport Layer Security (TLS) handshake, or stream concurrency limits
     (`SETTINGS_MAX_CONCURRENT_STREAMS`).
   - *Commitment:* Uncommitted. No request `HEADERS` or `DATA` have been sent
     for this attempt.
2. **`HeadersSent`:**
   - The HTTP/2 transport has accepted the request `HEADERS`
     (`:method = POST`, `:path = /<service>/<method>`, `:scheme`,
     `:authority`, metadata). They may still be queued for transmission.
   - An HTTP/2 stream ID has been allocated.
   - *Commitment:* Conditionally uncommitted. If the remote peer responds with
     `REFUSED_STREAM` or `GOAWAY` showing the stream was never processed, the
     attempt remains uncommitted.
3. **`BodyStarted` (Request-Body Send Phase):**
   - The client has entered the request-body send phase. Data may be queued,
     blocked by flow control, or already on the wire.
   - Ambiguous loss in this phase does not prove non-execution and cannot
     trigger transparent retry. Explicit peer evidence of non-processing can
     still allow it before response commitment, subject to retry and deadline
     limits.
4. **`ResponseCommitted`:**
   - In sequential unary and server-streaming calls, ordinary initial response
     headers commit the attempt against policy and transparent retry.
   - A valid non-OK trailers-only response is a terminal status and may remain
     eligible for policy retry. It does not by itself prove non-execution for
     transparent retry.
   - In sequential paths, the current client conservatively treats non-200
     responses as committed, including some HTTP fallback responses other
     clients treat as trailers-only.
5. **`TrailersReceived`:**
   - The client has received `grpc-status` and optional `grpc-message` or error
     details in trailers or a trailers-only response.
   - Terminal state of the RPC attempt.
6. **`Cancelled`:**
   - The caller cancelled the RPC (`CallHandle::cancel`) or the request
     deadline expired (`DEADLINE_EXCEEDED`).
   - Terminal state. Must never trigger retry.

---

## 3. Pre-Fix Baseline Analysis (`pbrs-grpc/src/client.rs`)

This section records the exact pre-RT-02 baseline outcome. Section 6 records
the post-fix assertions.

### Baseline Implementation
Before RT-02, `unary` and `server_streaming` in `pbrs-grpc/src/client.rs` executed the following loop:

```rust
let mut retried = false;
loop {
    let live = channel.grab(cancel_rx.clone(), deadline, wait).await?;
    let (slot, gen) = (live.slot, live.gen);
    match run_unary(...).await {
        Err(status)
            if !retried
                && status.is_transport()
                && channel.inner.endpoint.can_redial() =>
        {
            retried = true;
            channel.inner.discard(slot, gen).await;
        }
        result => return result,
    }
}
```

In `pbrs-grpc/src/status.rs`, `status.is_transport()` is defined as:
```rust
pub(crate) fn from_h2(err: impl Into<h2::Error>) -> Self {
    let err = err.into();
    let mut status = Self::unavailable(err.to_string());
    if h2_lost_connection(&err) {
        status.mark_transport();
    }
    status.with_cause(err)
}

fn h2_lost_connection(err: &h2::Error) -> bool {
    err.is_io() || err.is_go_away() || err.reason() == Some(h2::Reason::REFUSED_STREAM)
}
```

### The Safety Flaw
`run_unary` and `run_server_stream` first called `open(...)`, which sends
`HEADERS`. They then immediately called `send_bytes(...)`, which sends the
entire serialized request `DATA` frame with `end_stream = true`, and awaited
`resp_fut.await`.

If the connection dropped while awaiting `resp_fut.await` (TCP reset, broken
pipe, remote peer crash, or network timeout), this happened:

1. `h2::Error` was classified as `err.is_io() == true`.
2. `Status::from_h2` called `status.mark_transport()`.
3. `status.is_transport()` returned `true`.
4. `unary` and `server_streaming` discarded the dead connection slot, redialed
   a new TCP/TLS connection to the server, and **re-transmitted the request
   frame**.
5. If the server application handler had received the first request and
   started execution, the server executed the handler a **second time**.

### Empirical Proof in Baseline Tests
In `pbrs-grpc/tests/retry_safety.rs`, deterministic test fixtures reproduce this exact regression:
- **`scenario_b_unary_drops_after_request_dispatched_baseline_retries`**:
  The server receives the request, increments an atomic execution counter from
  0 to 1, and abruptly drops the TCP connection before sending response
  headers. The client catches `is_transport()`, redials, and executes again.
  The counter becomes **2**.
- **`scenario_b_server_streaming_drops_after_request_dispatched_baseline_retries`**:
  Server-streaming has the same outcome; the execution counter becomes **2**.

### Contrast with Streaming RPCs
`client_streaming` and bidirectional (`bidi`) calls use `open_retrying()`.
That helper only retries when `open()` fails *before* request `DATA` frames are
sent. Once `open()` returns, the caller-held `StreamSender` takes over and no
automatic transport retry is attempted. A [configured policy](#streaming-request-accounting)
can separately replay buffered input on a qualifying peer status.

---

## 4. Official gRFC A6 Transparent Retry Rules

Under [gRFC A6](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md)
(pinned `grpc/proposal@6342be7`), strict eligibility rules govern transparent
retries.

### Permitted Transparent Retries
Transparent retry requires positive proof that the server application never
processed the request. It remains subject to retry, replay and deadline limits.
Examples of non-processing evidence include:

1. **Pre-Stream / Connect Failures:**
   - Failure to acquire a connection or stream slot.
   - Handshake failure (connection refused, DNS failure, TLS negotiation failure).
   - Connection closed by peer while idle in the pool, before request
     `HEADERS` were dispatched.
2. **HTTP/2 `REFUSED_STREAM`:**
   - RFC 7540 §8.1.4 explicitly specifies:  
     *"REFUSED_STREAM: The endpoint refused the stream prior to performing any application processing on the stream."*
   - Transparent retry on `REFUSED_STREAM` is guaranteed safe even if request
     data was transmitted.
3. **HTTP/2 `GOAWAY` with `last_stream_id < stream_id`:**
   - If the server sends a `GOAWAY` frame where `last_stream_id` is less than
     the stream ID allocated for this RPC, HTTP/2 guarantees the server never
     processed the stream.

### Prohibited Transparent Retries
Transparent retry is **strictly forbidden** in all of the following conditions:

1. **Ambiguous Connection Loss During the Request-Body Phase:**
   - Once the request-body send phase begins, a transport error without proof of
     non-processing is ambiguous. Treat the request as potentially executed; it
     must **not** be transparently retried.
2. **Response Headers Received (`ResponseCommitted`):**
   - Ordinary initial response `HEADERS` commit the RPC (and, for hedged unary
     calls, commit the hedge race and cancel competing attempts). Later
     connection loss or stream resets fail the call. A trailers-only terminal
     status is handled separately.
3. **Stream Resets with Other Error Codes:**
   - `RST_STREAM` with `CANCEL`, `INTERNAL_ERROR`, `PROTOCOL_ERROR`, or
     `STREAM_CLOSED` does not prove non-processing. It cannot by itself trigger
     transparent retry.
4. **Explicit Application Error Statuses:**
   - A `grpc-status`, including `UNAVAILABLE`, does not prove the application
     did not process the request. The status alone cannot trigger transparent
     retry; a configured policy may evaluate it for policy retry.
5. **Caller Cancellation or Timeout:**
   - Client-side `CallHandle::cancel` or local deadline expiration immediately terminates the RPC.

---

## 5. Transport-Evidence-Based Replay Rules for RT-02

For task RT-02, `pbrs-grpc` must implement this design:

### 1. Classification of Transport Errors
Replace the single boolean `status.is_transport()` with fine-grained transport evidence:

```rust
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum TransportEvidence {
    /// Failure occurred before request HEADERS were dispatched (e.g. idle pool drop).
    PreHeaders,
    /// Remote peer explicitly sent HTTP/2 REFUSED_STREAM.
    RefusedStream,
    /// Remote peer sent GOAWAY with last_stream_id < stream_id.
    GoawayUnprocessed,
    /// Connection dropped after request bytes were sent without proof of non-execution.
    AmbiguousLoss,
}
```

### 2. Transparent Retry Decision Matrix

Eligibility also depends on retry and replay availability, cancellation and
remaining deadline. `YES` means the evidence permits a retry, not that a retry
is guaranteed.

| State at Failure | Error Cause | Transparent Retry Eligible? | Reason |
|---|---|:---:|---|
| `Queued` / Connect | `ECONNREFUSED` / connection-attempt timeout | **YES** | Server never saw request |
| `Queued` (Idle Slot) | Server closed idle connection | **YES** | Request never written to socket |
| `HeadersSent` / `BodyStarted` | `REFUSED_STREAM` | **YES** | RFC 7540 §8.1.4 non-processing guarantee |
| `HeadersSent` / `BodyStarted` | `GOAWAY (last < stream_id)` | **YES** | RFC 7540 §6.8 non-processing guarantee |
| `BodyStarted` | IO Error / Broken Pipe / TCP Reset | **NO** | Ambiguous: server may have executed |
| `BodyStarted` | `RST_STREAM(CANCEL / INTERNAL)` | **NO** | Reset does not prove non-processing |
| `ResponseCommitted` | Any stream / transport error | **NO** | Response headers already arrived |
| Any | Local cancellation / Deadline | **NO** | Caller cancelled or timed out |

### 3. Never Promise Exactly-Once Semantics
Transport-level protocols cannot deliver exactly-once semantics across network
partitions. If a server receives a request, commits mutations, and crashes
before sending headers:

- At-most-once safety requires the client to **fail fast**
  (`Status::unavailable("connection lost after request transmission")`) rather
  than replaying.
- Exactly-once guarantees require application-level idempotency tokens or
  deduplication layers, such as transactional deduplication tables keyed by
  request UUID. They do not come from transport replay.

---

## 6. Regression Baseline & Verification Matrix

The test suite in `pbrs-grpc/tests/retry_safety.rs` establishes the
verification baseline:

| Test Scenario | Condition | Verified Behavior | Regression Baseline Role |
|---|---|---|---|
| **Scenario A1** (`scenario_a_connection_refused_wait_for_ready_retries_safely`) | `ECONNREFUSED` on initial dial with `wait_for_ready` | Connect retries until server starts; execution counter = 1 | Verifies safe transparent retry before headers |
| **Scenario A2** (`scenario_a_refused_stream_retries_safely`) | Server sends HTTP/2 `REFUSED_STREAM` on attempt 1 | Client transparently redials to attempt 2; execution counter = 1 | Verifies safe transparent retry on explicit refusal |
| **Scenario B (Unary)** (`scenario_b_unary_drops_after_request_dispatched_baseline_retries`) | Server receives request, increments counter to 1, drops connection before headers | Client redials; server executes attempt 2; counter reaches 2 | **Regression reproducer**: Proves unsafe duplicate execution baseline in RT-01. RT-02 will assert counter remains 1. |
| **Scenario B (Streaming)** (`scenario_b_server_streaming_drops_after_request_dispatched_baseline_retries`) | Server receives request, increments counter to 1, drops connection before headers | Client redials; server executes attempt 2; counter reaches 2 | **Regression reproducer**: Proves unsafe duplicate execution on server-streaming. |
| **Scenario C (Unary)** (`scenario_c_unary_response_headers_committed_no_retry_on_stream_error`) | Server sends response headers (response committed), then `RST_STREAM` | Client returns `Err(Status::unavailable)`; counter remains 1 | Confirms no retry after response commitment on unary |
| **Scenario C (Streaming)** (`scenario_c_server_streaming_response_headers_committed_no_retry`) | Server sends response headers + 1 item, then `RST_STREAM` | Client returns `Err(Status::cancelled)`; counter remains 1 | Confirms no retry after response commitment on streaming |

All 9 test cases in `pbrs-grpc/tests/retry_safety.rs` pass deterministically.
Scenarios A-C are the RT-02 regression harness; scenario D covers RT-03.
