# Set timeouts, retries and load balancing by method

<a id="grpc-service-configuration"></a>
<a id="service-config-retry-semantics-approved-contract"></a>
<a id="11-no-exactly-once-promise"></a>
<a id="141-policy-retries-re-execute-no-exactly-once"></a>

Use `Channel::service_config` to set method defaults and opt into retry or
hedging. **Enable repeated attempts only when the handler can safely run more
than once.** A lost response can leave the result unknown. For writes, use
a stable request ID and deduplicate it on the server.

## On this page

- [Configure a channel](#configure-a-channel) and [match a method](#match-a-method)
- [Bound attempts and latency](#bound-attempts-and-latency)
- [Decide whether a call can retry](#decide-whether-a-call-can-retry)
- [Budget replay storage](#budget-replay-storage) for uploads
- [Share a retry budget](#share-a-retry-budget) and [respect server pushback](#respect-server-pushback)
- [Diagnose an unexpected result](#diagnose-an-unexpected-result)
- [Resolver and health settings](#resolver-and-health-settings), including load balancing

For the proof that each retry needs, see the [retry safety contract](retry-contract.md).
To set defaults for every call instead, see
[bound the time of every call](guides/production-service.md#bound-the-time-of-every-call).

<a id="1-scope-and-opt-in-principle"></a>
<a id="12-reviewed-public-api-shape"></a>

## Configure a channel

This policy gives `SayHello` a two-second deadline and up to three attempts
on `UNAVAILABLE`. Each retry needs time, replay space and enough tokens.

```rust
use pbrs_grpc::{Channel, Status};

fn configure(channel: Channel) -> Result<Channel, Status> {
    channel.service_config(
        r#"{
            "methodConfig": [{
                "name": [{"service": "hello.Greeter", "method": "SayHello"}],
                "timeout": "2s",
                "retryPolicy": {
                    "maxAttempts": 3,
                    "initialBackoff": "0.1s",
                    "maxBackoff": "1s",
                    "backoffMultiplier": 2,
                    "retryableStatusCodes": ["UNAVAILABLE"]
                }
            }],
            "retryThrottling": {"maxTokens": 4, "tokenRatio": 1}
        }"#,
    )
}
```

Service configuration ships with the default `pbrs-grpc` build. Configure
the channel once, then clone it to share the retry budget. To keep a
working handle when trying new JSON, call `channel.clone().service_config(json)`.

Use `ServiceConfig::parse(json)` or `ServiceConfig::parse_value(&value)`
to validate without opening a connection. Invalid settings return
`Code::InvalidArgument`. Inspect the active document with
`channel.service_config_doc()` and look up the selected entry with
`config.method_config("hello.Greeter", "SayHello")`.

<a id="3-method-selection-and-precedence"></a>
<a id="5-durations-bytes-and-unknown-fields"></a>
<a id="131-document-shape"></a>

## Match a method

The most specific matching `methodConfig` entry wins as a whole. Order
doesn't matter. Each entry can list several selectors in `name`.

| Scope | Selector |
| --- | --- |
| One method | `{"service":"hello.Greeter","method":"SayHello"}` |
| Every method on a service | `{"service":"hello.Greeter"}` |
| All remaining calls | `{}` or an empty or omitted `name` list |

Duplicate selectors and a method without a service are invalid. The parser
ignores unknown fields, so check the parsed entry for misspelled settings.

| Setting | Native client behavior before interceptors run |
| --- | --- |
| `timeout` | The shorter of the request timeout and the method timeout applies. The channel default applies only without either. |
| `waitForReady` | An explicit request setting wins. Otherwise a true method or channel setting enables waiting. Set a deadline to bound the wait. |
| `maxRequestMessageBytes`, `maxResponseMessageBytes` | Unsigned byte counts that fit `usize`. The smaller of the method and channel limits wins. The defaults allow 4 MiB inbound and unlimited outbound. |

Use nonnegative durations in seconds with the `s` suffix and at most nine
fractional digits, such as `"0s"` or `"0.250s"`.

<a id="4-retry-policy-fields-and-validation"></a>
<a id="6-attempt-deadline-and-replay-byte-budgets"></a>
<a id="61-attempt-budget"></a>
<a id="62-deadline-budget-rt-03"></a>
<a id="132-retry-policy-fields"></a>

## Bound attempts and latency

Choose at most one of `retryPolicy` and `hedgingPolicy` per entry.
Both require integer `maxAttempts` of at least two, including the first
attempt. Values above five become five. Use uppercase gRPC status names
for portability. The native parser also accepts case-insensitive names
and integer codes from 0 through 16.

| Policy | Fields and behavior |
| --- | --- |
| `retryPolicy` | Requires `initialBackoff`, `maxBackoff`, a positive finite `backoffMultiplier` and a `retryableStatusCodes` array. Each retry multiplies the previous base delay. The client caps the base at `maxBackoff` before applying ±20% jitter. |
| `perAttemptRecvTimeout` inside `retryPolicy` | Limits individual unary and server-streaming attempts. An empty status list requires this field and retries only local attempt expiry. To retry a peer's `DEADLINE_EXCEEDED`, list that code explicitly. |
| `hedgingPolicy` | Unary only. Without `hedgingDelay`, overlapping sends can start immediately. A code in `nonFatalStatusCodes` can advance the next send. Omit the list to treat every error as fatal. |

One overall deadline covers admission, connection setup, attempts and waits.
Each attempt gets the remaining time. Cancellation or expiry interrupts
backoff. A zero initial delay can produce a burst of retries.

<a id="2-transparent-retry-vs-application-policy-vs-cross-endpoint-picks"></a>
<a id="7-commitment-what-may-and-may-not-retry"></a>
<a id="14-test-vectors-for-fl-08-side-effects-and-execution"></a>
<a id="142-commitment-and-streaming"></a>

## Decide whether a call can retry

A call **commits** when the client rules out another attempt. Ordinary
response headers commit the call before the first message. A non-200 HTTP
response also commits it. A retryable gRPC error sent as trailers only can
still qualify. For a hedge, ordinary headers select the winner and cancel
the other attempts. The winner's final status can still be an error.

Without a policy, the client can retry only with
[proof the server never processed the request](retry-contract.md), such as
`REFUSED_STREAM`. A connection loss after transmission alone gives no such
proof. Each eligible attempt permits one transparent redial outside the
policy count. `Channel::from_io` cannot redial. A policy retry can reach
a different endpoint and repeat the work.

<a id="63-replay-byte-budget-rt-06"></a>
<a id="143-budgets"></a>

## Budget replay storage

For a sequential retry policy, each call can retain up to its effective
outbound message limit, or **4 MiB** when outbound size is unlimited.
Count transmitted payload bytes after compression, excluding each five-byte
gRPC prefix. The encoding limit still applies to the uncompressed message.

Native uploads also share **16 MiB** across a channel and its clones.
This budget includes prefixes and reserved frame slots. Even empty messages
use space. These are [logical byte limits](resource-budgets.md). Transport
buffers, allocator overhead and logs consume additional memory.

<a id="why-did-my-upload-stop-after-the-first-attempt"></a>

Exhausting replay storage disables further attempts. The first send still
uses the usual admission limits. A local size or send-budget rejection
can return `RESOURCE_EXHAUSTED` before transmission. During backoff the
call keeps its RPC slot and replay storage while releasing the connection
lease, stream and send permits.

### Retrying a small client upload

Use `Channel::client_streaming` or `Channel::bidi` with a nonempty
`retryableStatusCodes` list. Uploads use the overall deadline and
status-based retries. Poll the call while writing so a full queue can drain.
Close every sender when finished to signal the end of the request.

Keep the same sender across attempts. If the server reads `a` and `b` and
rejects the call in trailers only, a replacement can replay `a` and `b`
before consuming `c`. Every consumed message must fit. For input closed
before the first poll, the entire upload must fit. A bidirectional call
with preclosed input also needs a successful request half-close.

`Channel::client_streaming_from_stream` and `Channel::bidi_from_stream`
poll an owned stream directly. They provide a single pass over the input.
For another call, supply fresh input. This also applies to external Tower
streams with the `tower` feature.

<a id="why-did-a-blocked-send-return-cancelled"></a>

### When a bidirectional call fails

`sender.send(message).await` confirms local queue admission. A peer can finish early and
leave a waiting sender with `CANCELLED` even when the RPC succeeds. Read
the response through its final status. Use a server acknowledgement to
decide where to resume. Drop the response stream to release its RPC slot,
including after a clean end. `CallHandle::cancel()` can stop a blocked
upload even while the response remains unread.

<a id="8-throttling"></a>
<a id="what-happens-when-eight-requests-fail-at-once"></a>
<a id="should-workers-share-a-channel"></a>
<a id="can-retry-throttling-delay-an-accepted-unary-reply"></a>
<a id="why-did-a-server-refusal-affect-another-method"></a>
<a id="can-a-late-success-change-a-retry-decision"></a>

## Share a retry budget

`retryThrottling` starts full. Both `maxTokens` and `tokenRatio` must be
positive finite numbers. Capacity is at most 1,000 tokens. The bucket
allows every initial attempt. A retryable status, qualifying local
attempt timeout, nonfatal hedge failure or explicit refusal costs one
token, including on the last attempt. Another attempt needs **more than half**
the capacity after that debit. A success restores `tokenRatio` up to capacity.

In the example, two consecutive `UNAVAILABLE` responses leave two of four
tokens. That blocks attempt three. Later successes help future calls.
They cannot reopen a retry already declined. A peer's explicit refusal
also costs one token on a method without a policy. Local cancellation,
encoding failures and decoder errors leave the balance unchanged.

A sequential unary call restores credit in the same poll that returns a
reply accepted by response hooks. For a streaming response, read through
the terminal status to settle the budget. A successful hedge credits once.

<a id="which-retry-policy-applies-to-calls-already-in-flight"></a>

After a resolver refresh, calls retain their original attempt limit and
status codes. The shared balance scales to the new capacity and subsequent
successes use the new ratio. Disabling then re-enabling throttling starts
a full bucket. Separately connected channels have independent budgets.

### Two uploads and recovery

If one upload holds the last replay space during backoff, a second upload
can send and still lack room to retry. Cancelling the waiting call frees
its storage. The earlier peer failure still counts against the token
balance. In an isolated call, `channel.retry_stats().throttled` increases
when the bucket blocks a retry. Exhausting replay space leaves it unchanged.

For example, start with six tokens and a refund of three. Two rejected
uploads leave four. The next rejection leaves three, blocking a retry.
One successful first attempt restores the full six.

<a id="9-server-pushback"></a>
<a id="15-test-vectors-for-fl-09-pushback-and-amplification"></a>

## Respect server pushback

A server can attach `Pushback::Delay(duration)` or `Pushback::DoNotRetry`
with `Status::with_retry_pushback`. Inspect the result with
`Status::retry_pushback`.

| `grpc-retry-pushback-ms` in a valid status block | Effect |
| --- | --- |
| `0` or decimal milliseconds through `2147483647` | Sets the next delay. After a sequential retry the next ordinary delay starts at `initialBackoff`. An in-flight hedge can replace the schedule. |
| Signed, repeated, malformed, out of range or containing extra leading zeros | Stops new retries and hedges. Already dispatched hedges can complete. |

<a id="10-observability"></a>
<a id="did-the-upload-time-out-on-this-client"></a>

## Diagnose an unexpected result

`Channel::retry_stats()` snapshots shared counters. It covers unary and
server-streaming calls plus native sender-based uploads with a status
retry policy. `policy_retries` counts dispatched retries. Check
`transparent_retries`, `hedged_sends`, `per_attempt_timeouts`,
`pushback_delays`, `pushback_refusals`, `throttled` and `exhausted`
to explain the difference between calls and attempts.

For streaming replies, `committed_ok` can mean the caller received a
stream that later failed. Count individual attempts with
`LifecycleObserver::on_attempt_start` and calls with `on_call_end`.
Use `on_cancellation` to distinguish local expiry from a peer timeout.
An expiry can trigger both attempt and call callbacks.

<a id="which-server-answered-a-hedged-call"></a>

### What does a retry look like in the log?

With full binary logging, sending `a`, replaying it and then sending `b`
produces two `ClientMessage` entries. The server can receive three messages.
Look for the selected peer on `ServerHeader` or, for trailers-only responses,
`ServerTrailer`.
Group events by `call_id` and order by `sequence_id_within_call`.
Keep sink callbacks short and nonblocking.

<a id="who-cancelled-the-server-stream"></a>
<a id="who-cancelled-a-client-streaming-or-bidi-upload"></a>
<a id="why-did-a-reset-upload-log-a-server-trailer"></a>
<a id="can-logging-change-a-peer-error-into-a-timeout"></a>
<a id="does-a-slow-logger-change-the-retry-budget"></a>
<a id="what-if-i-cancel-while-the-client-logs-a-response-message"></a>
<a id="what-if-my-upload-fails-during-a-reply"></a>
<a id="why-did-servertrailer-follow-cancel"></a>
<a id="can-the-server-finish-successfully-while-my-upload-fails"></a>
<a id="what-if-the-final-status-spans-several-frames"></a>
<a id="what-if-i-cancel-during-response-decoding"></a>
<a id="what-if-i-cancel-while-the-client-logs-a-trailer"></a>

| Observation | How to interpret it |
| --- | --- |
| `CANCELLED` or an HTTP/2 reset | A peer status appears on `ServerTrailer`. A local cancellation can produce `Cancel`. If both appear, use the returned RPC status to determine which outcome won. |
| Cancellation during message logging or decoding | The synchronous callback finishes. Cancellation can discard the result even with an OK trailer queued. A local cancellation costs no retry token. |
| A deadline crossed during trailer logging | A peer error already selected can still reach the caller and debit the budget once. The elapsed deadline prevents another attempt. |
| `sender.fail(status)` races the reply | Continue reading. The peer's final status can win. Writing trailers on the server doesn't establish that the client has received every frame. |

<a id="can-i-read-trailers-after-the-deadline"></a>

After `message().await` returns `Ok(None)` on a clean end, saved trailers
remain available through `trailers().await` even after the deadline.
Receiving the final message alone gives no such guarantee.

<a id="133-throttling-lb-precedence"></a>
<a id="16-fl-04-cross-reference-lb-interaction"></a>

## Resolver and health settings

The resolver chooses the load balancer for the shared connection pool.
Use `ResolverConfig::with_default_service_config(json)` before connecting
to choose a policy for static addresses or a DNS fallback.
A valid [DNS TXT choice](resolver-contract.md#dns-service-config-choices)
takes precedence. A malformed refresh keeps the last valid policy.

`Channel::service_config` overrides method defaults, retry settings and
health settings on that handle and its subsequent clones. It leaves the
pool's load balancer and existing health watches in place.

- `loadBalancingConfig` takes precedence over `loadBalancingPolicy`.
  Provide a nonempty list of single-policy objects. The resolver picks the
  first registered policy. Invalid options on that choice reject the
  update. Direct parsing validates every supplied payload.
- An absent or null `healthCheckConfig` disables the health watch. An
  object enables it unless the channel disables health checking with
  `ChannelConfig::default().health_checking(false)`.
  Set `serviceName` to watch one service. Missing, null or empty names
  request server-wide health.
- `connectionScaling.maxConnectionsPerSubchannel` lets a channel
  [open more connections](guides/transport-controls.md#open-more-connections-at-the-stream-limit)
  to a backend at its stream limit. It replaces the channel's own number, up
  to `ChannelConfig::max_connections_per_subchannel_limit`.

### Write your own load balancing policy

Register an `LbPolicyFactory` before connecting, then name it in
`loadBalancingConfig`. Its `build` receives the options as JSON and returns a
`LoadBalancer`. An error there rejects the service config.

- `LoadBalancer::picker` runs when the set of usable endpoints changes. An
  endpoint that fails to connect leaves the set until its retry delay ends.
- `EndpointPicker::pick` runs for every attempt with the call's path and
  metadata. Return `endpoint`, `fail` with a status, or `wait`.
  `wait` holds only calls that wait for ready. Others fail as unavailable.
- `endpoint_with` also takes a closure that runs when the attempt ends. Its
  outcome has the status code, or `None` if the attempt was abandoned, and
  any ORCA load the server reported.

A custom policy can be the child of `outlier_detection` or `priority`.
[Complete example](https://docs.rs/pbrs-grpc/latest/pbrs_grpc/lb/trait.LbPolicyFactory.html) ·
[Tests](../pbrs-grpc/tests/custom_routing.rs)

<a id="13-test-vectors-for-fl-07-invalid-config"></a>
<a id="open-questions-for-maintainer"></a>

See the [parser and refresh tests](../pbrs-grpc/tests/service_config.rs),
[retry tests](../pbrs-grpc/tests/policy_retry.rs) and
[streaming status tests](../pbrs-grpc/tests/streaming_final_status.rs)
for executable cases.
