# Service-Config Retry Semantics (Approved Contract)

Use a validated JSON service config to enable retries for selected methods.
Without a policy, the kernel performs at most one transparent retry and only
with proof the server did not process the request. A policy may re-execute the
handler; applications must provide their own idempotency or deduplication.

A DNS resolver selects the inner document from an ordered TXT choice list.
[DNS publishing example and refresh rules](resolver-contract.md#dns-service-config-choices)

This is the implementation contract for selection, replay, throttling, and
pushback. Unary retry and hedging ship, as does server-streaming retry before
commitment. All four native call shapes settle the retry budget (§8).
Native [client uploads](#retrying-a-small-client-upload) and
[bidirectional calls](#when-a-bidirectional-call-fails) can retry
with an open sender within the [buffer limits](#63-replay-byte-budget-rt-06).
Applications handle replay of externally supplied Tower input streams.

- **Task:** FL-06 ("Approve explicit service-config retry semantics")
- **Pinned Standards:** gRFC A6 (client retries) at
  `grpc/proposal@6342be729b96478a2897ceb208a8cddcd832a17b`, gRFC A21
  (service-config error handling), gRFC A24 (LB policy selection)
- **Work Package:** FL lane (Fleet & LB behavior), Wave 4
- **Depends on:** RT-03 (absolute deadline), RT-06 (byte budget), FL-04
  (round_robin and churn recovery)
- **Feeds:** FL-07 (parse/validate), FL-08 (unary execution), FL-09
  (pushback/amplification budgets)
- **Related Documents:** [retry-contract.md](retry-contract.md) (commitment
  boundaries, transparent retry), [resource-budgets.md](resource-budgets.md)
  (byte admission), [grfc.md](grfc.md) (A6 status row)
- **Status:** decision record. It approves semantics only; it does not change
  code. The existing `ServiceConfig` parser and unary/hedging executors are
  reviewed against this contract, not the other way around.

---

## 1. Scope and opt-in principle

The service config is a JSON document, attached with
`Channel::service_config` (or delivered later by a resolver), that supplies:

1. per-method defaults: `timeout`, `waitForReady`, message caps,
   `retryPolicy` / `hedgingPolicy`;
2. channel-wide `retryThrottling`;
3. `loadBalancingConfig` selection (A24; policies land in FL-03/FL-04/CH lanes);
4. [`healthCheckConfig`](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-health-config/README.md) (A17). A missing or null setting disables the watch. An object enables it unless the channel switch is off. Set `serviceName` to a nonempty string to watch one service. An omitted, null or empty name requests server-wide health. A malformed setting invalidates the config. On refresh the last valid policy stays active.

Retry rules:

- **No policy, no policy retry.** A method without `retryPolicy` gets exactly
  the pre-existing behavior: at most one transparent redial under the
  [retry contract](retry-contract.md) evidence rules, nothing else. FL-07 must
  keep the no-config path byte-identical.
- **Policy is method-scoped and explicit.** The operator names the methods (or
  service/default wildcards, §3) whose handlers are safe to re-execute. The
  kernel cannot infer idempotency.
- **Retry and hedging are mutually exclusive** on one method: a document
  setting both on the same entry is invalid. (Hedging execution already ships
  for unary; this card approves retry semantics and records hedging only where
  the two share machinery: throttling, pushback, observability.)

## 2. Transparent retry vs application policy vs cross-endpoint picks

Three mechanisms move a call to a new attempt. They have different safety
arguments and must never be conflated:

| Mechanism | Trigger | Safety argument | Attempt budget |
|---|---|---|---|
| Transparent retry | Transport failure with proof of non-execution: pre-headers loss, `REFUSED_STREAM`, or `GOAWAY(last < stream_id)` | Server application provably never saw the request ([retry-contract.md](retry-contract.md) §4–5) | At most once per attempt; never consumes a policy attempt |
| Application policy retry | Terminal attempt outcome whose code is in `retryableStatusCodes` (or a per-attempt timeout), attempts remain, throttling allows, no `DoNotRetry` | Operator asserted the method is retry-safe; re-execution is accepted, not disproven | Consumes one of `maxAttempts` |
| Cross-endpoint pick | Any (re)acquire of a connection: initial dial, transparent redial, or policy attempt | LB/routing decision, not a safety argument: picking a different endpoint does not make an ambiguous execution safe | Governed by the enclosing mechanism |

Consequences:

- A policy retry re-acquires through the normal LB path (FL-04 discard
  routing, per-address backoff, health gating where enabled), so a retry may
  land on another endpoint. That is a routing outcome, not a correctness
  claim: if the first attempt executed remotely, the retry executes again.
- An ambiguous execution — connection loss after request bytes were sent
  without `REFUSED_STREAM`/`GOAWAY` evidence — is surfaced to the caller as
  `UNAVAILABLE` ("connection lost after request transmission" family) with an
  **unknown outcome**: the handler may or may not have run. Callers must be
  able to distinguish this from success; the kernel must never silently
  convert it into either a success or a transparent replay. Only an explicit
  `retryPolicy` listing `UNAVAILABLE` may turn a later such failure into
  another attempt, and then only as a counted policy attempt.
- Interceptor or caller-initiated re-invocation ("call-site retry") is outside
  this contract: the kernel sees it as a new call.

## 3. Method selection and precedence

Each `methodConfig` entry carries a `name` list of `{service, method}`
selectors; an empty field is a wildcard. Resolution for a call:

1. an exact `service` + `method` match wins;
2. else a service-wide default (`service` set, `method` empty) wins;
3. else the global default (both empty) wins;
4. else no entry covers the call (no policy, no defaults).

Selector rules:

- A missing `name` key, or an explicitly empty `name` array, covers everything
  (global default).
- `method` without `service` is invalid.
- The same `(service, method)` pair in two entries is invalid (duplicate).
- Precedence is by specificity, not document order: a later service default
  still beats an earlier global default.

Non-retry defaults in an entry: `waitForReady` (bool), `timeout`
(protobuf-JSON duration, §5), `maxRequestMessageBytes` /
`maxResponseMessageBytes` (unsigned integers). Message caps tighten only: a
method entry never loosens an explicit channel cap (tightest-wins in
`wire_for`).

## 4. Retry policy fields and validation

`retryPolicy` is valid only with all of:

| Field | Type | Rule |
|---|---|---|
| `maxAttempts` | integer | Required. Must be ≥ 2 (a policy that cannot retry is a config error, not a silent no-op). Values above 5 are clamped to 5 per A6. Non-integers and values < 2 are invalid. |
| `initialBackoff` | duration string | Required. Must parse per §5. |
| `maxBackoff` | duration string | Required. Must parse per §5. |
| `backoffMultiplier` | number | Required. Must be positive and finite. |
| `retryableStatusCodes` | array | Required. An empty array with `perAttemptRecvTimeout` retries only expired attempts. A prompt peer error is returned to the caller. Use gRPC integer codes 0–16 or case-insensitive names. Quoted numeric strings accepted by `Code::from_str` also work. An invalid entry identifies its index in the configuration error. |
| `perAttemptRecvTimeout` | duration string | Optional. When present must parse per §5. |

Backoff between attempts is jittered exponential: for retry index `n`
(`n = 0` is the first retry),

```
delay(n) = min(initialBackoff * multiplier^n, maxBackoff) * U[0.8, 1.2)
```

i.e. ±20% uniform jitter per A6. The jitter source needs decorrelation, not
cryptographic strength.

`maxAttempts` counts attempts including the first: `maxAttempts: 3` permits
one initial attempt plus two retries.

## 5. Durations, bytes, and unknown fields

- Durations use protobuf-JSON form: `"3.2s"` — decimal seconds with up to 9
  fractional digits and a mandatory `s` suffix. Negative, suffix-less,
  over-precise (> 9 fraction digits), non-numeric, or overflowing values are
  invalid. `"0s"` is valid (zero backoff / immediate per-attempt timeout is
  the operator's choice).
- Byte limits must be unsigned integers fitting `usize`.
- Unknown top-level and per-method fields are **ignored** (forward
  compatibility), never errors. Unknown LB policy names parse as skippable
  entries per A24. Unknown *values* in known retry fields (bad code names,
  malformed durations) are validation errors, not skips.
- Whole-document validation is eager (`ServiceConfig::parse` fails with
  `InvalidArgument` naming the first bad entry); per A21 a resolver-supplied
  update that fails validation keeps the last good document.

## 6. Attempt, deadline, and replay-byte budgets

### 6.1 Attempt budget

- Attempts are 1-based; `attempts_made >= maxAttempts` ends the call with the
  last outcome. Exhaustion of a retryable outcome is recorded distinctly
  (`exhausted`) from fail-fast on a non-retryable code.
- A transparent redial inside an attempt does not consume a policy attempt.
- Cancellation (`CallHandle::cancel`) and overall-deadline expiry interrupt
  retry backoff and pushback waits. Hedged sends waiting on throttling poll
  cancellation and the deadline before admission. A signal arriving after
  that poll can race the send.

### 6.2 Deadline budget (RT-03)

One absolute deadline spans queueing, connect, TLS, attempts, backoff, and
replay. Every attempt sends the *remaining* timeout derived from the original
deadline, never a reset full duration.

- For unary and server-streaming requests, `perAttemptRecvTimeout` caps
  each attempt at `min(overall deadline, attempt start + perAttemptRecvTimeout)`.
  If the local timer fires while the overall call still has time, the client
  can retry even with `"retryableStatusCodes": []`. Attempt limits, throttling,
  commitment and `DoNotRetry` still apply.
- If the **server returns `DEADLINE_EXCEEDED`** before commitment, an empty
  list gives you the original error after one attempt. List that code only
  if it is safe to send the request again. A retry triggered by the peer
  status counts toward `policy_retries` and leaves `per_attempt_timeouts`
  unchanged. [Compare the two policies against grpcio](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-peer-deadline-20261212/README.md).
- Overall-deadline expiry surfaces `DEADLINE_EXCEEDED` (or the transport's
  terminal mapping); it is never converted into a success and never retried
  past the deadline. Overflow/rounding in remaining-time computation must
  fail toward expiry, never extend the deadline.

### 6.3 Replay-byte budget (RT-06)

Policy retries reuse encoded frames. Unary and server-streaming requests
use the following rules.

- Unary and server-streaming calls encode once (`encode_msg` under the
  method's `wire_for` caps). Eligible requests retain one segmented frame
  across attempts.
- Each attempt acquires a byte-budget permit for the frame length before
  sending; permits release on every exit path (success, failure,
  cancellation, encode error, peer reset). Oversized frames fail locally
  with `RESOURCE_EXHAUSTED` before any send and are not retryable outcomes.
- A configured retry policy uses the selected finite method/channel outbound
  encoding cap as its per-call replay budget, or **4 MiB** when outbound
  encoding is unlimited. The published `MessageLimits` default remains
  **4 MiB inbound, unlimited outbound**. Replay accounting measures the
  actual encoded payload, including compressed bytes; the fixed five-byte
  gRPC header is additional. The encoding cap separately checks the original
  uncompressed payload before sending.
- A frame exceeding the replay budget still gets its first send, subject to
  the existing encoding and byte-admission checks. The call becomes committed:
  ownership transfers to that attempt without a retained replay clone, and
  no policy or transparent replacement follows its failure. Upload and binary
  logging release their frame owners before waiting for the response. Gzip
  expansion can exhaust replay storage without rejecting a valid first send.
  If the server rejects that send before ordinary response headers, a
  qualifying failure still counts toward [throttling](#8-throttling).
- Bounded policy backoff holds the frame and RPC admission but no connection
  slot, stream, or byte permit. This is logical payload accounting, not an
  allocator/RSS cap: shared slices can retain larger backing allocations,
  and segment metadata and logging sinks have separate costs. See
  [resource-budgets.md](resource-budgets.md) §3.2. Calls without a retry policy
  and hedging retain their existing replay behavior; this policy bound does
  not establish a default memory bound for those calls.

#### Retrying a small client upload

Use a method `retryPolicy` with retryable status codes only when the
server can safely process the same messages again. For example, pass this
JSON to `Channel::service_config` to allow one retry on the method used
by the peer probe.

```json
{
  "methodConfig": [{
    "name": [{"service": "oracle.Input", "method": "Upload"}],
    "retryPolicy": {
      "maxAttempts": 2,
      "initialBackoff": "0.1s",
      "maxBackoff": "1s",
      "backoffMultiplier": 2,
      "retryableStatusCodes": ["UNAVAILABLE"]
    }
  }]
}
```

**Poll the call while producing messages** if you might fill the sender
queue. The first attempt sends as messages arrive. Close every sender
when finished. A small batch that fits in the queue can also close
before the first poll.

**Keep using the same sender.** Suppose the server reads `a` and `b`,
then returns a retryable error in trailers only. You can still send
`c`. The replacement attempt sends the buffered `a` and `b` before `c`,
even if the sender is still open. A full queue can make you wait
during backoff. The [public example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-closed-upload-replay-20261207/native.rs)
and [three-client comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-closed-upload-replay-20261207/README.md#when-the-server-rejects-an-open-upload)
show how the caller and server observe the retry.

**Check the final response.** A successful send means the local queue
accepted the message. The server can finish early, and a pending write
can then return `Cancelled` even though the call succeeded. Only enable
retries if your handler can safely process the same input again.

The client retains each encoded envelope once, including its compression
flag. It adds the transmitted payload lengths, excluding **every** five-byte
prefix, against the finite outbound cap or 4 MiB default. A second 16 MiB
budget shared by the channel and its clones charges the envelopes including
prefixes and reserved frame slots. Even empty messages consume shared
space. A live upload can span many HTTP/2 writes. Each replayed message
releases its send permit when HTTP/2 accepts it.
This bounds replay accounting. Allocator overhead, transport buffers and
binary logs have separate costs.

If either limit is exceeded, the client discards the replay copy and
continues the first send under its usual admission limits. Ordinary
headers release the replay copy as soon as any active writer is finished
with it. During backoff the call keeps its RPC slot and replay charge,
releasing the stream, connection lease and send permits. The overall
deadline still applies. Uploads do not retry on a per-attempt receive
timeout.

#### Why did my upload stop after the first attempt?

Two uploads on the same `Channel` or its clones can both reach the
server and receive `UNAVAILABLE`, yet only one may have room to keep a
replay copy. While the first call waits for the server's requested
delay to pass, the other can still send. If its message does not fit in
the remaining replay space, it returns the server error without a retry.

Check how `channel.retry_stats().throttled` changes during an isolated
call. This counter covers the whole channel. Running out of replay
space leaves it unchanged. If the call has a replay copy and the
[token balance](#8-throttling) falls to half capacity or less, the
counter increases when the bucket blocks its retry.
Cancelling a waiting call frees its replay space. The earlier peer
failure still counts against the bucket.
[Walk through five calls on one connection](#two-uploads-and-recovery)

## 7. Commitment: what may and may not retry

Commitment here means "this call will not be re-sent by the kernel":

- **Sequential unary and server-streaming retries:** ordinary initial response
  headers commit the attempt before any response message. Non-200 responses
  also commit. A valid non-OK gRPC trailers-only response can remain eligible
  for a policy retry. A head first observed after a local reset is treated as
  committed because the reset can hide whether it ended the stream.
  Transparent retry still requires the evidence in
  [retry-contract.md](retry-contract.md).
- **Opt-in unary hedging.** Ordinary initial response headers select that
  attempt as the winner. The coordinator cancels in-flight siblings and
  suppresses scheduled hedges. An error in the winning attempt's final
  trailers is the call outcome. [Wire test for header commitment and cancellation](../pbrs-grpc/tests/policy_retry.rs)
- **Native client uploads.** After a retryable trailers-only status the
  client can resend the saved bytes and resume a live producer. Input
  closed before the first poll has a known message count and must fit
  entirely in the buffer. Each retry starts at message one and sends
  `grpc-previous-rpc-attempts`. Ordinary response headers commit. Missing
  replay data, a local input error or a transport reset alone cannot
  trigger replay.
  [Closed and live uploads across three clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-closed-upload-replay-20261207/README.md)
- **Native bidirectional calls.** A retryable trailers-only error can
  trigger replay while a sender is open. Every consumed message must fit
  the same buffer limits. A replacement starts at message one and resumes
  the queue after sending the saved bytes. An input closed before the
  first poll still requires successful request half-close. Ordinary
  response headers commit the call even if you keep sending.
  [Bidirectional commitment across three clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-bidi-replay/README.md)
- **Tower input streams.** Callers must supply fresh input for another call.
- In the sequential retry path, committed, oversized, cancelled, or expired
  calls cannot retry. A retryable code on an already-committed stream is a
  terminal outcome.

### When a bidirectional call fails

**Only enable retries if repeating the whole request is safe.** A server
can process every message and still return `UNAVAILABLE` without sending
initial headers. Both attempts can run the handler. For writes, use
application-level deduplication or resume from a server-confirmed position.

For the [two-message example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-bidi-replay/native.rs),
change the method name in the [upload policy](#retrying-a-small-client-upload)
from `Upload` to `Bidi`. Start polling the call with `tokio::spawn(call)`
before filling the queue. Send the messages, then call `sender.close()`
when finished. The response side stays open.

- **Keep the same sender.** If the server reads `a` and `b` and returns
  only retryable error trailers, the client can start another attempt
  without waiting for `c` or a half-close. It sends `a` and `b` again
  before any new input. In the [three-client comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-bidi-replay/README.md#retrying-with-an-open-sender),
  all three replacement handlers read `a`, `b`, `c` in order.
- **Respect queue pressure.** During backoff a full queue makes
  `sender.send(message).await` wait. A successful send means the local
  queue accepted the message. Use a server acknowledgement to decide
  where to resume if the call ultimately fails.
- Once ordinary response headers arrive, the client cannot retry. Keep
  reading `stream.message().await` to the end. An error can arrive before
  the first reply or after earlier replies. [What if the upload fails
  while a reply is being logged?](#what-if-my-upload-fails-during-a-reply)
- **Release the RPC slot.** With `max_concurrent_rpcs(1)`, the next call
  can return `RESOURCE_EXHAUSTED` while you still hold the previous
  `Streaming` response, even after a clean end or an error. Read any
  trailers you need and call `drop(stream)` or let it go out of scope.
  [Check the one-slot example](../pbrs-grpc/tests/streaming_final_status/sender_logging.rs).

## 8. Throttling

Channel clones share one retry token bucket across their methods. Service
config JSON requires finite positive `maxTokens` and `tokenRatio`.
The maximum capacity is 1000 tokens inclusive. Fractional capacities up to
that limit are accepted and the parser retains the supplied ratio precision.
The pinned gRFC specifies the ceiling in both descriptions of the field.
grpc-go checks the same ceiling when parsing a document with `methodConfig`.
C-core parses an integer capacity and truncates fractional ratios after three
decimal places. When the capacity and effective refund are representable
in thousandths, native clients count those units exactly. With four starting
tokens, two refusals and ten successes at `tokenRatio: 0.1`, a failed
probe leaves exactly two tokens and its retry is suppressed. With a ratio
of `0.5004` the native client preserves the genuine surplus after two
successes. Java and C-core truncate that ratio to `0.500`.
[Measured attempts across three clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-throttle-precision-20261207/README.md) · [A6 validation](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#validation-of-retrythrottling) · [grpc-go parser](https://github.com/grpc/grpc-go/blob/12f41e017d38ce2bc477775348b0f94fa98d168e/service_config.go#L211-L266) · [C-core parser](https://github.com/grpc/grpc/blob/507a953784e9ea8e02b2bae95f0c0568eb1b6ac1/src/core/client_channel/retry_service_config.cc#L56-L110)

- The bucket starts full. Sequential unary, server-streaming and eligible
  client-upload attempts debit one token, down to zero, on a retryable
  status, a qualifying per-attempt timeout, or a server refusal to retry.
  A qualifying last attempt still costs a token. A retry can proceed only
  when the balance **after that debit** exceeds half of `maxTokens`.
  Every call can send its first attempt.
- When a unary or server-streaming request exceeds replay storage, the
  original send can still reach the server. A trailers-only response with
  a listed code, a refusal to retry, or both costs **one** token. The client
  returns the peer status without scheduling another attempt. A request
  rejected locally before dispatch costs zero. In the
  [same-channel comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-replay-throttle-20261212/README.md),
  the next call made two attempts with the native client and three with
  grpcio 1.84.0 and grpc-go `dd51b1c90aaf` after a qualifying response.
  If you share a channel across request sizes, a large failure can
  suppress a retry on a later small call. In the
  [overlapping call test](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-replay-throttle-20261212/README.md#overlapping-a-large-and-a-small-call),
  all three clients made two attempts when the large request fit the
  replay buffer.
- A successful sequential unary call credits `tokenRatio` up to the
  capacity, including on a method without a retry policy. A server refusal
  also applies on an unconfigured method. Other fatal statuses, local
  admission failures, caller cancellation and a local deadline that wins
  before a reply leave the balance alone. [A deadline during trailer
  logging](#does-a-slow-logger-change-the-retry-budget) can still leave
  a completed failure to account for. An in-flight sequential call keeps
  the bucket it selected with its method policy.
- A sequential server-streaming call credits the bucket once when it observes
  a successful end of stream, including on methods without a retry policy.
  A valid trailers-only OK earns credit immediately. For a response with a
  body, the caller must read to completion or drain it with `trailers()`.
  An open or abandoned stream earns no credit. After commitment an observed
  retryable peer status or a peer refusal debits the bucket once. Commitment
  prevents another attempt on that call. Local read and framing errors leave
  the bucket alone. [Public clients against an official server](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-stream-throttle-20261207/README.md)
- While throttling stays enabled, a resolver update preserves the fraction
  of the channel's retry budget that remains. For instance, a balance of
  two out of four tokens becomes four out of eight. A new credit ratio
  applies to later completions, including those from calls already in flight.
  Each call still uses the qualifying statuses in its original method policy.
  Ordinary decimal configurations round the scaled balance down to the
  nearest milli-token. Disabling and re-enabling throttling starts a fresh
  bucket. A separately connected channel also starts full.
- A6 leaves config replacement unspecified. C-core scales the old balance
  and forwards old call completions to the replacement. grpc-go creates a
  fresh full bucket when it reapplies service config.
  [Native DNS and wire regressions](../pbrs-grpc/tests/service_config.rs) ·
  [Contention measurements and balance conversion](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-resolver-throttle-20261207/README.md) ·
  [C-core](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_throttle.cc#L44-L126) ·
  [grpc-go](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/clientconn.go#L1133-L1153)
- A client-streaming call credits a complete, decoded OK response. A
  bidirectional call settles an observed terminal response like a server
  stream. A qualifying peer error on either shape debits the bucket even
  though the caller supplies its input only once. An error supplied by that
  caller leaves the bucket alone. [Streaming request accounting](retry-contract.md#streaming-request-accounting)
- Each unary hedge debits one token for a configured nonfatal peer or
  transport failure, or a peer refusal to retry. The first attempt goes out
  even with a depleted bucket. When an attempt takes the balance to half or
  below, unsent hedges stop. An outstanding attempt can still deliver the
  response and a successful call refunds `tokenRatio` once. Caller
  cancellation, locally malformed responses and ordinary fatal application
  statuses leave the budget alone. Against grpcio, two consecutive failing
  calls with four initial tokens sent two attempts and then one, matching
  grpc-java. The peers differ on in-flight attempts and committed failures.
  [Hedging attempts and peer differences](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-hedge-throttle-20261207/README.md)
- A throttled call reports its last RPC status and increments `throttled`
  (§10).

### What happens when eight requests fail at once?

All eight get a first attempt. With `maxTokens: 16` and `tokenRatio: 1`,
the first seven retryable failures can each schedule a retry. The eighth
brings the balance to half, so further failures cannot schedule retries
until enough calls succeed.

In [four waves of eight failed unary calls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-outage-retry/README.md),
pbrs-grpc, grpc-go and grpcio each sent **39 attempts with throttling and
96 without**. A fixed 25 ms server pushback made retries arrive closer
together than jittered backoff. If you send the same delay to many callers,
check whether your service can handle the burst when that delay expires.

### Should workers share a channel?

If workers should share one retry budget, apply `service_config` once and
clone the configured `Channel`. Creating a new channel per worker can increase
the load on an already failing service, even when the address is identical.

With the same 16-token policy, [32 failed unary calls](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-outage-load/README.md)
sent **39 attempts on one channel and 46 on two**. Recovery differed too.
After 16 successes, one channel could retry both probes. With two channels
each had only eight successes, so both probes returned `UNAVAILABLE` without
retrying. We observed this on pbrs-grpc, grpc-go and grpcio.

### Can retry throttling delay an accepted unary reply?

On the native sequential path, once the response hooks accept a successful
unary reply, the client restores credit and returns the reply in the same
poll. A hook that rejects the reply earns no credit. Cancellation can
still win [during decoding](#what-if-i-cancel-during-response-decoding).

This matters when you race a call against another future with
`tokio::select!`. Previously, waiting for the retry gate could yield even
after the hook accepted the reply. If the other branch won and dropped
the pending call, the channel lost the credit.

To check this on a real channel, start with four tokens and spend two on
`UNAVAILABLE` attempts. Let the next call receive an OK reply. The
[regression test](../pbrs-grpc/tests/policy_retry/credit.rs) uses up the
task's cooperative budget in the response hook and drops the call if it
yields afterward. The server then fails the first attempt of a third call.

| Second call | Tokens left after the third call's first failure | Third call |
|---|---:|---|
| Accepted, `tokenRatio` 2 | 3 | Retries once and succeeds |
| Accepted, `tokenRatio` 1 | 2 | Returns `UNAVAILABLE` |
| Rejected by hook, `tokenRatio` 2 | 1 | Returns `UNAVAILABLE` |

Run `cargo test --locked -p pbrs-grpc --test policy_retry unary_credit_survives`.
The threshold is strict. With exactly half the tokens left, the client
can start another call but cannot retry this one.

### Why did a server refusal affect another method?

All methods on a native channel share one retry budget. Suppose a method
with no retry policy returns `UNAVAILABLE` with `grpc-retry-pushback-ms`
set to `-1`. That explicit refusal spends one token under
[A6 throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#throttling).
An ordinary `UNAVAILABLE` on the same method spends none.

Now call a second method that can retry `UNAVAILABLE` once. Its first
attempt fails with that status. Starting with four tokens, the refusal
and this failure leave two. That is exactly half, so the native client
stops. Starting with six, four remain and the client tries again.

The table counts attempts on the **second method**. The server would
return `OK` on the second attempt.

| Initial tokens | First method | Native | grpc-go `dd51b1c` | grpcio 1.84.0 |
|---:|---|---:|---:|---:|
| 4 | Explicit refusal | 1 | 1 | 2 |
| 6 | Explicit refusal | 2 | 2 | 2 |
| 4 | Ordinary error | 2 | 2 | 2 |

If you switch from grpcio, a call that recovered on retry can now
return `UNAVAILABLE` in the first row. The grpcio server saw the same
native counts with and without a busy trailer logger.
[Replay the three clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-throttle-20261207/README.md#compare-a-refusal-across-three-clients).

The native client records the failure and checks the resulting balance
in one synchronous step. This removes a chance to lose the charge if
another branch drops the call after the logger returns. To exercise
both unary and server-streaming calls, run
`cargo test --locked -p pbrs-grpc --test policy_retry credit::`.

### Can a late success change a retry decision?

A later credit helps future attempts. It cannot reopen a retry the client
already declined. For example, two active calls share two of four tokens
when a DNS update raises capacity to eight and the success credit to
three. The remaining balance scales to four. Both calls retain their
original limit of two attempts.

- If the success arrives first, the balance rises to seven. The failure
  leaves six, so the other call retries. A second failure leaves five.
  The next call gets one attempt if the server keeps failing.
- If the failure arrives first, the balance falls to three and the call
  ends. The success brings it to six. The next call gets two attempts.

### Which retry policy applies to calls already in flight?

The native client keeps each call's original retryable status codes and
attempt limit. All calls on the channel share the updated token balance.
For example, suppose a DNS update removes `DEADLINE_EXCEEDED` from the
retryable codes. If the server returns that status before commitment,
an earlier call still spends a token and can retry. A new call that gets
the same status spends nothing and stops after one attempt. This example
assumes no server pushback.

Suppose the update also raises the attempt limit from two to three.
Start with four of eight tokens and a credit of three per success.
Three earlier calls finish together with `OK`, `UNAVAILABLE` and
`DEADLINE_EXCEEDED`. Both failures count under the old policy. Which
call gets to retry depends on the order the client handles the replies.

The next `UNAVAILABLE` gets just one attempt. A success then restores
three tokens. Each retry the earlier calls used leaves one fewer attempt
for the call after that success.

| Retries used by the two earlier failures | Attempts on the next failure | Attempts after one success |
| ---: | ---: | ---: |
| 0 | 1 | 3 |
| 1 | 1 | 2 |
| 2 | 1 | 1 |

These are the allowed outcomes for this policy and balance. To check the
[generated client against a loopback server](../pbrs-grpc/tests/service_config.rs)
with scripted DNS answers, run
`cargo test --locked -p pbrs-grpc --test service_config resolver_update_`.
The tests force both reply orders for a pair, then release groups of two
and three together. They compare handler starts with `Channel::retry_stats()`.

**Migrating from grpc-go?** In [two resolver update tests](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a6-throttle-20261207/README.md#what-changes-when-the-retry-budget-is-refreshed),
the pinned Go client started new calls with a full budget. Its first
new failure reached the server three times. The native client shared
the remaining balance, so that call reached the server once.

## 9. Server pushback

The server may steer retries with `grpc-retry-pushback-ms` in a valid
parsed gRPC status block:

| Field value | Meaning |
|---|---|
| Negative integer, unparseable or non-ASCII value, value outside the signed 32-bit range, or repeated field values in that block | `DoNotRetry`: once processed, no new policy retry or hedge is started. An outcome ready when the coordinator polls takes priority over a waiting send; an outcome becoming ready afterward can still race admission. The sequential retry path can record `pushback_refusals`; already-started hedges may continue, including transparent redials under the existing limits. |
| Canonical non-negative decimal `ms` up to 2,147,483,647 | With `retryPolicy`, the next retry waits this long and a dispatched retry records `pushback_delays`. The next ordinary backoff starts at `initialBackoff`. With `hedgingPolicy`, the next unsent hedge waits this long. A later outcome from an in-flight attempt may replace the schedule. Subsequent hedge sends use `hedgingDelay`. |

The native receiver accepts `0` for immediate retry. A leading sign or a
redundant leading zero triggers `DoNotRetry`, including `+0`, `-0`, `00`
and `0001`. The same parser handles initial headers and trailers. The server
sends the delay through `Status` and reserves `grpc-*` metadata keys.
[A6 pushback](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#pushback) · [Wire parsing cases](../pbrs-grpc/src/wire/frame_reader.rs)
Cancellation and overall-deadline expiry interrupt a pushback wait. The
`pushback_delays` counter applies to dispatched sequential retries; hedged
sends use `hedged_sends`.

## 10. Observability

Every unary and server-streaming call records into channel-scoped lock-free
`RetryStats`, whether or not a policy is attached (so exporters can compute
retry rates). Counters: `calls`, `policy_retries` (attempts actually sent,
per-attempt timeouts included), `transparent_retries`, `hedged_sends` past
the first, `throttled`, `pushback_delays`, `pushback_refusals`,
`per_attempt_timeouts`, `exhausted`, `committed_ok`, `committed_err`.
Once in-flight calls settle, `committed_ok + committed_err == calls`. On
server-streaming calls, `committed_ok` records a response stream returned to
the caller. A later error reported while reading that stream can still debit
the retry budget under §8.

Other observability surfaces include:

- `Channel::retry_stats()` snapshots (always on, no sampling flag).
- Lifecycle observer hooks (`on_attempt_start` and attempt guards).
- Channelz stream/message accounting per attempt.
- OTel export of these counters is GF-01/A96 work; this card approves the
  counter meanings, not the exporter.

### What does a retry look like in the log?

When the native client retries an RPC, the binary log shows the request
you made. A sequential retry sends the bytes again. With full logging
enabled you see one `ClientHeader`, one `ClientMessage` for each message
you wrote and one `ClientHalfClose` if sending completed. For example,
if you send `a`, the client replays it, and you then send `a` again,
the log contains two messages. The server can receive three.

Suppose backend A returns `UNAVAILABLE` before sending initial metadata
and the policy retries on backend B. The client waits for the retry
decision before logging the rejection.

| What happens next | What the client logs |
| --- | --- |
| B succeeds | B's address on `ServerHeader`, then its response and a single `OK` trailer |
| B also rejects the call with trailers only, exhausting the policy | One `ServerTrailer` with B's address, status and captured metadata |
| You cancel during backoff | A local `Cancel` and no trailer from A |
| A had already sent ordinary response headers | A's headers commit the call. Its final error is logged and the client skips B. |

Use `LifecycleObserver::on_attempt_start` to count attempts and
`Channel::retry_stats` for aggregate counters. [The replay tests](../pbrs-grpc/tests/policy_retry/binlog.rs)
inspect the HTTP/2 requests and the client log on two round-robin backends.

```sh
cargo test --locked -p pbrs-grpc --test policy_retry -- binlog:: transparent_refusal_replays
```

### Which server answered a hedged call?

With header logging enabled, look for the TCP peer on `ServerHeader`.
For a trailers-only response, check `ServerTrailer`. A hedged unary
call can have two requests in flight. If A returns a nonfatal
`UNAVAILABLE` and B succeeds, the log shows B's address and one `OK`
trailer. If both reject the call, the chosen error supplies both the
address and the captured metadata. A local cancellation or deadline
during a delay discards A's rejection.

With full logging, the client records one request even if both servers
receive it. If the first attempt stops partway through the upload, the
first complete write supplies the message and half-close. If no attempt
finishes writing, only the client header appears on the request side.

In the [two-server grpcio example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a16-hedge-20261212/README.md),
both servers receive `hello` and B answers `ok`. The client log contains
six entries, in this order.

```text
ClientHeader → ClientMessage → ClientHalfClose
ServerHeader (B) → ServerMessage → ServerTrailer (OK)
```

Count attempts with `LifecycleObserver::on_attempt_start`. If you write
a custom `Sink`, keep callbacks short and nonblocking. Concurrent callbacks
can finish out of order. Group entries by `call_id` and use
`sequence_id_within_call` to read them in order.

```sh
cargo test --locked -p pbrs-grpc --test hedge_binlog_order
```

### Who cancelled the server stream?

A `CANCELLED` status alone cannot tell you. With client binary logging
enabled on a single attempt, look at the event that ended the RPC.

| What happened | What the client logs |
| --- | --- |
| The server returned `CANCELLED`, even in a trailers-only response | One `ServerTrailer` with status 1 and the peer's message. No local `Cancel`. |
| You called `CallHandle::cancel()` during a blocked upload before the server replied | One `Cancel`, even if you cancel the same call again. |
| You dropped the response stream before it finished | One `Cancel`. |

[Run the binary-log tests](../pbrs-grpc/tests/binlog.rs) with
`cargo test --locked -p pbrs-grpc --test binlog`. They also check that
calling `cancel()` after reading a peer's terminal status adds no
`Cancel` event.

### Who cancelled a client-streaming or bidi upload?

Keep track of which side ended the RPC. Suppose the server has read one
message, the request sender is still open and the server has sent no
response headers. With full binary logging the native client records
`ClientHeader` and `ClientMessage`. Look at the next event.

| Last event in this example | What happened |
| --- | --- |
| `Cancel` | The caller used `CallHandle::cancel()`. |
| `ServerTrailer` with status 1 and message `peer` | The server returned `CANCELLED` with that message. |

Both calls return `Code::Cancelled` before headers.

After a successful bidi reply, keep the sender open and call
`Streaming::message()` again. The log now includes `ServerHeader` and
`ServerMessage` before the same final event. Both paths return
`Code::Cancelled` on that read. If the peer sent the error, use
`status.message()` and `status.metadata()` to inspect its explanation
and trailing metadata. The [generated clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a16-live-cancel-20261212/README.md#after-the-first-bidi-reply)
show both cases against a Go server.

Enqueuing `StreamSender::fail` is a separate operation. A response
can win before the upload loop reads that error. [Run the upload tests](../pbrs-grpc/tests/binlog_stream_sender.rs)
with `cargo test --locked -p pbrs-grpc --test binlog_stream_sender`.

When comparing logs across SDKs, also record when the application
cancelled. In the [grpc-go comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-a16-live-cancel-20261212/README.md),
an immediate receive after local cancellation could log a trailer.
[A16](https://github.com/grpc/proposal/blob/master/A16-binary-logging.md#L70-L84)
allows client-side trailers for locally generated statuses.

### Why did a reset upload log a server trailer?

On a direct client-streaming or bidirectional call, you can close the
request sender before the client finishes writing. The server may then
reject the call with a trailers-only response and reset the HTTP/2
stream. A reset with reason `CANCEL` does not tell you who cancelled
the RPC.

When the queued rejection determines the result, look for a single
`ServerTrailer` with the peer's status, message and captured metadata.
This includes `CANCELLED` and `DEADLINE_EXCEEDED`. A peer rejection
alone produces no local `Cancel`. If you cancel while the request is
being encoded, a message event can still race the cancellation.
[The binary log schema](https://github.com/grpc/grpc-proto/blob/813330824839bfdd3abc52f41807095c0de2ec19/grpc/binlog/v1/binarylog.proto#L45-L59)
allows events after `Cancel`. Use the returned status to decide how to
handle the call.

The [HTTP/2 test](../pbrs-grpc/tests/closed_upload_precedence.rs)
holds the encoder until the client has processed the peer's headers
and reset. Run it with
`cargo test --locked -p pbrs-grpc --test closed_upload_precedence`.

### Can I read trailers after the deadline?

On `main`, once `message().await` returns `Ok(None)` on a clean end, you
can finish processing your replies and call `trailers().await` even after
the deadline passes. The native client keeps both text and binary
metadata. You can also call `trailers()` again after it succeeds. Those
lookups leave the retry budget unchanged.

**What if the server sends no replies?** It can end the call in the
initial headers. Check `response.metadata()` for custom fields before
calling `response.into_inner()`. If the client accepted OK in those
headers before expiry, the first `message()` still returns `Ok(None)`
after expiry. There are no separate trailers, so `trailers()` returns
empty metadata. This applies to server streaming and bidirectional calls.
If you cancel before the first read, it still reports `CANCELLED` while
the deadline is live or `DEADLINE_EXCEEDED` once time has run out.

**Using `pbrs-grpc 0.1.3`?** Read through the end and fetch trailers
before the deadline. Keep the metadata you need. On that version even a
completed empty response can time out on its first read.

Receiving one last message is different. The server can still finish with
an error. If you need every reply, keep reading until you see the final
status. If you only need the trailers, `trailers()` discards unread messages
and waits for that status. Both reads can time out while the status is
still unread.

[Compare the native client, Tonic and Python gRPC](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/deadline.md)
or run the native checks with a paused clock.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status deadline::
```

### Can logging change a peer error into a timeout?

On a direct call, the client keeps the error it has already received
from the peer. Suppose the server returns `UNAVAILABLE` before the
deadline and the deadline passes while your binary log sink is handling
`ServerTrailer`. The call still returns `UNAVAILABLE` with the server's
message and metadata. If the timer wins before a reply, the client
returns `DEADLINE_EXCEEDED`. A transport reset alone can also resolve to
a local timeout when the deadline has expired.

On a client-streaming or bidirectional upload with a retry policy,
a discarded rejection never reaches the binary log sink. If the server
refuses a retry or the last allowed attempt returns `UNAVAILABLE`, the
client logs the selected error. A deadline that passes during that
callback still leaves the peer error intact. The lifecycle observer
reports the error without a local cancellation.

After the first server-streaming or bidi reply, check the result of
`Streaming::message()` or `Streaming::trailers()`. If the client has
already read an error trailer when the sink starts, both methods keep
the peer's status, message, binary details and trailing metadata.
The attempt and call lifecycle events have already ended at response
headers. They cannot tell you how the stream ended.

The trailer must belong to this RPC. A custom decoder that runs past
the deadline and forwards another RPC's `UNAVAILABLE` still gets a
local timeout on the current read. [Run the decoder test](../pbrs-grpc/tests/streaming_final_status.rs)
with `cargo test --locked -p pbrs-grpc --test streaming_final_status streaming_decode_preserves_deadline`.

Keep sinks quick. They run inline and can delay delivery of a result.
The [generated client tests](../pbrs-grpc/tests/telemetry/peer_expiry.rs)
advance Tokio's paused clock during the callback. They cover all four
direct RPC shapes and retry policies on uploads whose sender has closed.
They check trailers-only replies, a status after one message, HTTP 503,
negative pushback and a silent peer.

```sh
cargo test --locked -p pbrs-grpc --test telemetry logging_a_peer_trailer
```

### Does a slow logger change the retry budget?

No. Once the native client has selected a qualifying peer error, it
charges the shared bucket **once**. If the deadline passes while the
sink logs that trailer, the call ends with the peer error and cannot
send again. The charge still matters to other calls on the channel.

Suppose a method without a retry policy receives `UNAVAILABLE` with
`grpc-retry-pushback-ms: -1`. That refusal costs one token. The next
method allows two attempts and its first attempt returns `UNAVAILABLE`.

| Starting tokens | After the refusal | After the next failure | Can the second call retry? |
| --- | --- | --- | --- |
| 4 | 3 | 2 | No, the balance is exactly half. |
| 6 | 5 | 4 | Yes, the balance is above half. |

Without the refusal, the first method's `UNAVAILABLE` costs nothing
and the second call can retry at both capacities. The [client test](../pbrs-grpc/tests/telemetry/peer_expiry/throttle.rs)
checks the attempts seen by an HTTP/2 server with and without a delayed
sink. It also checks errors after the first response message.

```sh
cargo test --locked -p pbrs-grpc --test telemetry peer_expiry::throttle
```

### What if I cancel while the client logs a response message?

A `ServerMessage` entry means the client saw a frame. Wait for the call
or read to finish before using the result. If `CallHandle::cancel()`
returns while your binary log sink is still handling a valid response
message, the client returns `CANCELLED` even with an `OK` trailer queued.

| Native client call | What you see |
| --- | --- |
| Unary or client-streaming | The call returns local `CANCELLED`. An open upload sender closes. |
| Server-streaming or bidirectional | The current `message()` returns local `CANCELLED`. The next read returns `Ok(None)`. A live bidi sender closes. |

The [generated client test](../pbrs-grpc/tests/telemetry/peer_expiry/throttle.rs)
starts one token below full and cancels from a second thread while the
sink waits. It checks the sequence of log entries and the next call's
actual HTTP/2 attempts. Neither a queued success nor a queued failure
changes the balance. With a four-token limit, the next failure takes the
balance from three to two and stops retries. With six, it goes from five
to four and a retry is allowed.

```sh
cargo test --locked -p pbrs-grpc --test telemetry cancelling_during_a_message
```

### What if my upload fails during a reply?

On a bidirectional call, keep reading after `sender.fail(status).await`.
The writer might still be processing earlier messages. If the server
finishes first, its response can win.

Here the server sends a valid reply and keeps trailers open. The client
is logging that reply when the upload stops. The peer observes the reset
before the log callback returns.

| What stops the upload | Current `message()` | Next `message()` | Client log after `ServerMessage` |
| --- | --- | --- | --- |
| The writer reaches `sender.fail(status)` | The reply | `CANCELLED` | One `Cancel` |
| The request encoder returns an error | The reply | `CANCELLED` | No further entry |
| The caller uses `handle.cancel()` | `CANCELLED` | `Ok(None)` | One `Cancel` |

Only the last case sets `handle.is_cancelled()`. In all three, the sender
closes and the shared retry budget stays unchanged. Keep the original
sender error if you need it for diagnostics. After headers, the reset
doesn't carry that error back to the reader.

[Check all three outcomes](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/README.md#when-the-upload-stops-during-a-reply)
with and without a retry policy on the bidi method. The result changes if
[the final trailers have already arrived](#why-did-servertrailer-follow-cancel).

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging
```

### Why did `ServerTrailer` follow `Cancel`?

Keep reading the response. On a native bidirectional call, the client can
receive the final status before your first read or while it logs that
reply. If the upload writer reaches `sender.fail(status)` after the
status arrives, you can see this sequence for a single call ID.

```text
ServerMessage → Cancel → ServerTrailer
```

In this case the current `message()` still returns the reply. The next
read returns `Ok(None)` for a peer success or the server's error with its
trailing metadata. An encoder error gives the same reads without the
`Cancel` event. Calling `handle.cancel()` during the message callback
instead interrupts the current read and leaves the retry balance unchanged.

For example, if both sides report `CANCELLED`, check the returned
`Status::metadata()` for a value you know the server sent. An error from
the peer can spend retry credit. A local cancellation cannot. Ordinary
response headers already prevent replay of this call.

[Reproduce the buffered response and check the next RPC](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/README.md#when-final-trailers-arrive-before-the-first-read).
For the opposite order, see [cancellation while logging a trailer](#what-if-i-cancel-while-the-client-logs-a-trailer).

### Can the server finish successfully while my upload fails?

Yes. A successful trailer write on the server leaves open when the
client receives it. Suppose your native bidirectional client is logging
the first reply and the upload writer reaches `sender.fail(status)`.
That first read still returns the reply. **Read once more.**

| When the client received the server's `OK` | Next `message()` | Retry budget |
| --- | --- | --- |
| Before the upload reset | `Ok(None)` with trailing metadata available | One success credit, capped at the limit |
| After the reset, even if the peer already wrote the bytes | `Err` with `CANCELLED` and no peer metadata | Unchanged |

If the peer reports an error instead, only a selected peer failure
that qualifies under [retry throttling](#8-throttling) can spend a token.
The current call has already received response headers, so it cannot
replay. Calling `handle.cancel()` while logging the reply interrupts
that read in all three [tested orders](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/README.md#when-trailers-cross-an-upload-reset).
Keep log sinks nonblocking. The test pauses a sink to make the order
reproducible.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status final_write_during_log
```

### What if the final status spans several frames?

Keep reading after the first reply. A server can finish writing
trailers while your client is still waiting for part of them.

In the [native bidirectional tests](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/README.md#when-the-reset-falls-between-trailer-frames),
an upload failure reset the stream between HTTP/2 `HEADERS` and
`CONTINUATION`. The next `message()` returned `CANCELLED`. The
client exposed no partial trailers, logged no `ServerTrailer` and
left the retry budget unchanged. When the client had already received
the full block, the next read returned the server's result instead.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status split_trailers
```

### What if I cancel during response decoding?

A custom `CodecMessage` decoder runs synchronously. If `CallHandle::cancel()`
returns while the decoder is running, the native client waits for the
decoder to return and discards its result. A queued `OK` or an error copied
from another call cannot turn that cancellation into a success or a peer
failure. With time left on the deadline, expect `CANCELLED` from the call
or the current `message()` read. A second read returns `Ok(None)`.

Without cancellation, your decoder can return an error with another RPC's
retry pushback. The caller sees the error and pushback. Neither this local
error nor cancellation changes the target's retry budget. If the client
already selected a peer trailer, see [trailer logging](#what-if-i-cancel-while-the-client-logs-a-trailer).

[Check the next RPC's retry count](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/decoder.md)
on all four native call shapes. Those tests close upload senders before
polling.
For an open sender, see [blocked writes](#why-did-a-blocked-send-return-cancelled).

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status decoder_cancel
```

### Why did a blocked send return CANCELLED?

Keep the RPC running while you write. If a response decoder rejects
a reply, the client closes the upload queue. A waiting `send()` then
returns `CANCELLED` even when nobody called `cancel()`.

To find the cause, await the client-streaming call or check the current
`message()` read on a bidirectional stream. In the [live upload tests](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-message-cancel/decoder.md#when-a-write-is-still-pending),
a decoder forwards another call's `INVALID_ARGUMENT` and negative retry
pushback. The caller sees both, while the blocked writer sees `CANCELLED`.
If the decoder cancels before returning, both see `CANCELLED` and the
caller gets no pushback. Neither case changes the target's retry budget.

```sh
cargo test --locked -p pbrs-grpc --test streaming_final_status live_upload::
```

### What if I cancel while the client logs a trailer?

Check the result returned to your code. All four native call shapes can
log both `ServerTrailer` and `Cancel` if you call `CallHandle::cancel()`
while the sink handles the trailer. The [cancellation event](https://github.com/grpc/proposal/blob/master/A16-binary-logging.md#L78-L84)
records your request. It does not tell you which result won.

| What the native client returns | Effect on the shared retry budget |
| --- | --- |
| A peer error with `grpc-retry-pushback-ms: -1` on a method without a retry policy | One token spent. The refusal counts even if this method cannot retry. |
| A retryable error on the last attempt of a unary or server-streaming call | One token spent per qualifying attempt. Only the final trailer reaches the sink. |
| A unary or client-streaming reply followed by a qualifying peer error | One token spent for the selected failure. Ordinary response headers already prevent replay. |
| A local `CANCELLED` from `Streaming::message()` | No token spent for the cancelled read. This includes a server-streaming or bidi read that observes cancellation just after polling the wire. |

The [generated client tests](../pbrs-grpc/tests/telemetry/peer_expiry/throttle.rs)
cancel from another thread while the sink waits. They check the next
call's attempt headers against [A6 throttling](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L161-L167).
For example, after two failed attempts and one failure on the next call,
a six-token bucket has three left and retries stop. An eight-token bucket
has five left and the next retry can proceed.

```sh
cargo test --locked -p pbrs-grpc --test telemetry cancelling_during_a_trailer
```

### Did the upload time out on this client?

A server can return `DEADLINE_EXCEEDED` even when you set no timeout.
On a direct upload without a retry policy, use
`LifecycleObserver::on_cancellation` to identify a local deadline.
An actual expiry can trigger two callbacks, one from the attempt and one
from the call. Count completed RPCs with `on_call_end`.

- For a client-streaming RPC, await the call to get the final status.
- For a bidirectional RPC, await the call for the response stream.
  A rejection before initial metadata can fail that await. After
  headers, keep reading `stream.message().await` until it returns
  `Ok(None)` or an error. A successful call event at headers doesn't
  guarantee that the stream will end successfully.

[Compare both cases against grpcio](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-upload-deadline-20261212/README.md).
A server reply and a request sender failing before expiry both preserve
the error without reporting a local timeout.

## 11. No exactly-once promise

Transport replay cannot deliver exactly-once execution across network
partitions: a server may process a request, commit mutations, and crash
before responding. Therefore:

- Transparent retry is allowed only with proof of non-execution (§2); all
  other transport failures fail fast with an unknown outcome.
- Policy retry is an operator assertion that re-execution is safe, not a
  kernel guarantee of single execution.
- Exactly-once requires application-level idempotency (request tokens,
  deduplication tables). Nothing in this contract provides it, and no API
  or document in the FL lane may claim it.

## 12. Reviewed public API shape

The API below is the approved surface for FL-07/08/09. Field and method
names are reviewed; FL-07 may add constructors or error variants but must
not rename or widen without re-review.

```rust
// Parse + inspect (FL-07). All parse failures: Status::invalid_argument
// naming the first invalid entry.
ServiceConfig::parse(json: &str) -> Result<ServiceConfig, Status>
ServiceConfig::parse_value(value: &serde_json::Value) -> Result<ServiceConfig, Status>
ServiceConfig::method_config(&self, service: &str, method: &str) -> Option<&MethodConfig>
ServiceConfig::lb_policies(&self) -> &[LbPolicyConfig]
ServiceConfig::retry_throttling(&self) -> Option<&RetryThrottling>
ServiceConfig::is_empty(&self) -> bool

pub struct MethodName { pub service: String, pub method: String }
pub struct MethodConfig {
    pub names: Vec<MethodName>,
    pub wait_for_ready: Option<bool>,
    pub timeout: Option<Duration>,
    pub max_request_message_bytes: Option<usize>,
    pub max_response_message_bytes: Option<usize>,
    pub retry_policy: Option<RetryPolicy>,
    pub hedging_policy: Option<HedgingPolicy>,
}
pub struct RetryPolicy {
    pub max_attempts: u32,              // parsed values > 5 stored as 5
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub backoff_multiplier: f64,        // always positive, finite
    pub per_attempt_recv_timeout: Option<Duration>,
    pub retryable_status_codes: BTreeSet<Code>,
}
pub struct RetryThrottling { pub max_tokens: f64, pub token_ratio: f64 }

// Attach + observe (FL-08/FL-09).
Channel::service_config(self, json: &str) -> Result<Self, Status>  // channel unchanged on Err
Channel::service_config_doc(&self) -> Option<ServiceConfig>
Channel::retry_stats(&self) -> RetryStats

// Backoff + pushback primitives.
retry_backoff(initial: Duration, max: Duration, multiplier: f64, retry_index: u32) -> Duration
Status::retry_pushback(&self) -> Option<Pushback>   // parsed from grpc-retry-pushback-ms
pub enum Pushback { Delay(Duration), DoNotRetry }
```

Deliberately crate-internal: the `RetryThrottler` bucket, the
policy-decision helper (`Proceed`/`Throttled`/`PushbackRefused`/`Declined`),
per-call throttle accounting and `TransportEvidence`.
Resolvers consume `parse_value` plus A21 keep-last-good handling at the
adoption site, not inside the parser.

## 13. Test vectors for FL-07 (invalid config)

Each vector is a document plus the expected `ServiceConfig::parse` outcome.
"Invalid" always means `Err` with `Code::InvalidArgument` whose message
names the offending entry/field; "valid" means `Ok` with the stated value.

### 13.1 Document shape

1. `not json` → invalid (not valid JSON).
2. `[]` → invalid (must be a JSON object).
3. `{"methodConfig": {}}` → invalid (`methodConfig` must be an array).
4. `{"methodConfig": ["x"]}` → invalid (entry must be an object).
5. `{"methodConfig": [{"name": {}}]}` → invalid (`name` must be an array).
6. `{"methodConfig": [{"name": [{"method": "M"}]}]}` → invalid (method
   without service).
7. Two entries both naming `{service: "s", method: "m"}` → invalid
   (duplicate). Two global defaults (`{}`, `{}`) are likewise duplicates.
8. `{"methodConfig": [{"name": [{}], "retryPolicy": {...}, "hedgingPolicy":
   {...}}]}` → invalid (both policies on one entry).
9. `{"methodConfig": [{"name": [{}], "futureField": 1}], "topLevelFuture":
   {}}` → valid; unknown fields ignored, entry otherwise empty.

### 13.2 Retry policy fields

Let `R(f)` be `{"methodConfig": [{"name": [{}], "retryPolicy": f}]}` with a
baseline `f0 = {"maxAttempts": 3, "initialBackoff": "0.1s", "maxBackoff":
"1s", "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}`:

10. `f0` → valid; `max_attempts == 3`.
11. `maxAttempts` missing / `1` / `0` / `-2` / `2.5` / `"3"` → invalid
    (required, integer, ≥ 2).
12. `maxAttempts: 7` → valid with `max_attempts == 5` (A6 clamp).
13. `initialBackoff` missing → invalid. `"100ms"` (no `s` suffix),
    `"-1s"`, `"1.1234567899s"` (> 9 fraction digits), `"abc"`, `0.1`
    (non-string), `""` → invalid.
14. `maxBackoff` missing → invalid; same malformed set as 13 → invalid.
15. `backoffMultiplier` missing / `0` / `-1.5` / `"2"` / `NaN` / `Infinity`
    → invalid (required, positive, finite). (JSON has no NaN/Infinity
    literals; they arrive via `parse_value` overlays.)
16. Missing `retryableStatusCodes` or a non-array value → invalid.
    `[]` is valid when `perAttemptRecvTimeout` is set. An empty array
    without a receive timeout is invalid.
17. Retry and hedging both accept `[14]`, `["UNAVAILABLE"]`,
    `["unavailable"]` and the native extension `["14"]` for the same code.
    An unknown name, an out-of-range integer or a non-integer status fails
    validation at that array index. [A6 retry and hedging policy fields](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#validation-of-retrypolicy)
18. `perAttemptRecvTimeout: "0.5s"` → valid. `"500ms"` / `"-2s"` →
    invalid like 13. Absent → valid with `None`.

### 13.3 Throttling, LB, precedence

19. `{"retryThrottling": {"maxTokens": 10, "tokenRatio": 0.5}}` → valid.
20. `retryThrottling` non-object / missing either field / `maxTokens: 0` or above 1000 /
    `tokenRatio: -1` / non-finite → invalid.
21. `loadBalancingConfig` with an unknown policy name → valid; selection
    skips it (A24). LB entries never invalidate the retry/throttling parse.
22. Entries `[{service s default with timeout 1s}, {exact s/m with timeout
    2s}, {global with timeout 3s}]` in any document order →
    `method_config("s", "m")` returns the exact entry; `method_config("s",
    "other")` the service default; `method_config("t", "u")` the global
    default; absent global → `None`.
23. The no-config path (`Channel` without `service_config`) resolves no
    entry and behaves exactly as before FL-07 (no policy struct, no
    throttler, no `RetryPolicy` lookup cost beyond a miss).

## 14. Test vectors for FL-08 (side effects and execution)

Vectors use a scripted handler with an atomic execution counter incremented
on handler entry (before any response/failure), plus the seeded
side-effect histories FL-08 already uses. "Counter" is server-side
executions; attempts are client-side sends. Baseline policy unless stated:
`maxAttempts: 3`, `initialBackoff: "0.01s"`, `maxBackoff: "0.05s"`,
`backoffMultiplier: 2.0`, `retryableStatusCodes: ["UNAVAILABLE"]`.

### 14.1 Policy retries re-execute (no exactly-once)

24. Script `[UNAVAILABLE, UNAVAILABLE, OK]` → client `OK`; counter == 3;
    `policy_retries == 2`, `committed_ok == 1`.
25. Script `[UNAVAILABLE × 5]` → client `UNAVAILABLE`; counter == 3;
    `policy_retries == 2`, `exhausted == 1`, `committed_err == 1`. Attempts
    stop at `maxAttempts` even though the failure stays retryable.
26. Script `[INTERNAL]` → client `INTERNAL`; counter == 1; `policy_retries
    == 0`, `exhausted == 0` (fail fast on a non-retryable code).
27. Unconfigured method, script `[UNAVAILABLE]` → client `UNAVAILABLE`;
    counter == 1; `policy_retries == 0`. No silent policy.
28. Seeded history asserting "unknown outcome ≠ success": script drops the
    TCP connection after handler entry with no policy → client
    `UNAVAILABLE`, counter == 1; the test asserts the error is surfaced
    (not `OK`, not a transparent second execution) and the verdict records
    the outcome as unknown.

### 14.2 Commitment and streaming

29. Server-streaming, trailers-only `UNAVAILABLE` before any message, then
    `OK` stream → client receives the full stream; counter == 2.
30. Server-streaming, one message then transport reset → client error;
    counter == 1; `policy_retries == 0` (committed at first message).
31. Server-streaming, response headers then `RST_STREAM` → client error;
    counter == 1; no retry (committed at headers).
32. Two buffered messages and a request half-close, followed by trailers-only
    UNAVAILABLE and then OK → two ordered uploads and one reported retry
    for both native client-streaming and bidirectional calls. With an open
    sender, both shapes replay the prefix and continue with new input.
    Ordinary headers, incomplete replay storage or only a
    transport reset → no policy replay.

### 14.3 Budgets

33. Per-attempt timeout: `perAttemptRecvTimeout: "0.05s"`, handler sleeps
    5 s then would reply `OK`; overall timeout 10 s → first attempt times
    out and retries without `DEADLINE_EXCEEDED` in the retryable set;
    `per_attempt_timeouts >= 1`. With a fast second script step, client
    `OK`.
34. Overall deadline wins: overall timeout 0.1 s, handler always sleeps
    5 s, generous `maxAttempts` → client `DEADLINE_EXCEEDED`; every attempt
    carried a shrinking `grpc-timeout`; no attempt starts after expiry;
    backoff sleeps are interrupted (assert elapsed ≪ attempts × sleeps).
35. Oversized request: message exceeding the method/channel encoding cap →
    local `RESOURCE_EXHAUSTED`, zero bytes sent, zero attempts recorded,
    no throttler debit (never ran).
36. Cancel during backoff: script `[UNAVAILABLE, ...]`, cancel the call
    while the first backoff sleeps → client `CANCELLED`; counter == 1; no
    second attempt; byte permit and RPC slot released (quiescence asserts).

## 15. Test vectors for FL-09 (pushback and amplification)

Same harness; outage scripts fail (near-)unanimously.

37. `DoNotRetry`: script `[UNAVAILABLE + pushback -1, ...]` → client
    `UNAVAILABLE`; counter == 1; `pushback_refusals == 1`,
    `policy_retries == 0`. Takes precedence over the retryable set and a
    full bucket.
38. Pushback delay: script `[UNAVAILABLE + pushback 200ms, OK]` → client
    `OK`; counter == 2; elapsed ≥ 200 ms (and ≫ the 10 ms-class computed
    backoff); `pushback_delays == 1`. Cancel during the pushback sleep →
    `CANCELLED`, counter == 1.
39. In a status block with a parseable `grpc-status`, negative, unparseable,
    non-ASCII, out-of-range, or repeated pushback values stop further policy
    retries.
40. Throttle drain: `retryThrottling: {maxTokens: 4, tokenRatio: 0.5}`,
    drive failures until balance ≤ half → next retryable failure does not
    retry (`throttled == 1`, counter increment of 1 for that call);
    successes refund and retries resume. First attempts are never gated.
41. Planned outage caps (`rpc-bench/scenarios/retry-outage.json`): all backends
    failing with a retryable code under the approved policy — attempt
    count, wire bytes, and concurrent work stay within the configured caps;
    recovery shows no synchronized retry storm (jitter spreads the second
    wave; assert with a distribution bound, not an exact sleep).
42. Hedging is not smuggled in: with a `retryPolicy` (not `hedgingPolicy`),
    concurrent duplicate sends for one call never occur (assert max
    in-flight attempts per call == 1 via the wire tap).

### Two uploads and recovery

Run `cargo test --locked -p pbrs-grpc --lib live_upload_contention_during_pushback`.
The [HTTP/2 test](../pbrs-grpc/src/client/streaming/upload_retry/tests/contention.rs)
uses a paused clock, room for one saved message, `maxTokens` of 6 and
`tokenRatio` of 3. Each sender stays open until the server replies.
The method policy allows one retry on `UNAVAILABLE`.

| Call | What happens | Tokens after the call or decision |
| --- | --- | --- |
| A | A client upload gets 60 seconds of pushback while B is open. | 5 |
| B | A bidirectional call sends its first message during A's wait. It has no room to replay the message after rejection. | 4 |
| A ends | Cancellation or deadline frees the slot and replay space. No second attempt arrives. | 4 |
| C | The message fits. The bucket blocks a retry after rejection. | 3 |
| D | A first attempt succeeds and earns three tokens. | 6 |
| E | Zero pushback allows one immediate replay with `grpc-previous-rpc-attempts: 1`. The peer returns OK. | 5 after rejection, then 6 |

A and B overlap. The peer reads an eight-byte envelope on each of six
attempts, then sees the client reset that stream after the early response.
The clock passes A's original retry time without another send.
This covers a controlled pair of callers. The outage and jitter check
in vector 41 remains open.

## 16. FL-04 cross-reference (LB interaction)

Each policy attempt re-acquires a connection through the pool/LB in force:

- Discards on the retry path route per-address (`discard_conn` with the
  RR address), so a poisoned endpoint is skipped by the next pick without
  tearing down healthy subchannels.
- Per-address backoff, health gating (where enabled), and graceful drain
  apply to retry re-acquires exactly as to new calls.
- New-call routing stays separate from retry: LB decides *where* an attempt
  goes; §§2/6/7 decide *whether* it goes. External-LB (passthrough/direct)
  paths are unaffected.

## Open questions for maintainer

1. **Clamp vs reject for `maxAttempts > 5`:** A6 says treat values above 5
   as 5; vector 12 follows that. Do we also want a loud diagnostic (log /
   channelz trace event) when clamping, so operators notice the silent
   reduction?
2. **`"0s"` backoff/pushback semantics:** vector 13 accepts `"0s"`. A zero
   initial backoff plus jitter yields ~zero sleeps (hot retry loop until
   throttling or attempts bite). Should `initialBackoff: "0s"` be invalid,
   or is operator's-choice with the attempt cap sufficient?
3. **Throttler scope:** the bucket is channel-lineage-wide. With a shared
   `Channel` serving hot and cold methods, one method's outage throttles
   the other's retries. Acceptable per A6, or do we want a documented
   per-method opt-out later?
