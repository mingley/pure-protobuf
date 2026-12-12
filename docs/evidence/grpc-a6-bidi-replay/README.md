# What can a bidirectional gRPC client retry?

**GF-07f · December 12, 2026 · gRFC A6 remains partial.**
The [native client at `76e29e5`](https://github.com/mingley/pure-protobuf/tree/76e29e571dada9f3d6c82ec43fcc1a66382cbd41)
matches grpcio and grpc-go on handler reads, attempts, reply publication
and final status in all eight cases below. With a two-attempt policy, each
client can retry a trailers-only `UNAVAILABLE` while the sender is open.
**Both attempts ran the handler.** See [how to enable retries safely](../../service-config.md#when-a-bidirectional-call-fails).

| First response | Request sender | [Rust now](native-open.jsonl) | [grpcio](grpcio.jsonl) | [grpc-go](grpc-go.jsonl) |
| --- | --- | --- | --- | --- |
| Trailers only | Closed | 2, OK | 2, OK | 2, OK |
| Trailers only | Open | 2, OK | 2, OK | 2, OK |
| Marked headers, then error | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |
| One reply, then error | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |
| Trailers only, policy removed | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |

Each cell gives server attempts and final status. Each “closed or open”
row covers two calls. [Rust at `044eb55`](native.jsonl) sent once in
all eight. [Rust at `2e792fa`](native-complete.jsonl) recovered the
closed case. Only the open, policy-enabled trailers-only case changed
in GF-07f. The [client-streaming control](../grpc-a6-closed-upload-replay-20261207/README.md)
still matched all six saved results. See the [separate open upload comparison](../grpc-a6-closed-upload-replay-20261207/README.md#when-the-server-rejects-an-open-upload)
for calls that return one response.

## Retrying with an open sender

The caller keeps using the original sender. When the server rejected
the first attempt after reading `a` and `b`, the replacement received
both messages without waiting for another write or EOF. Neither
attempt saw a request half-close in the open case above.

The [third-write comparison](between-open.jsonl) adds `c` after the
relay forwards the rejection. In five calls per SDK, every replacement
handler read `a`, `b`, `c` and request EOF in order. Each had
`grpc-previous-rpc-attempts: 1` and returned one `ok` reply. All
15 controls with ordinary response headers stopped after one attempt.
The earlier [GF-07e capture](#writing-after-a-rejection) shows where
the previous Rust client lost the opportunity to retry.

Write completion can differ even when the handler reads the same input.
The pre-call marker preceded replacement HEADERS in all 15 retries.
In this capture Rust returned before the relay saw those headers in all
five calls. Python returned after them in all five. Go returned before
them twice with three ambiguous results. Python's committed controls
also included local INTERNAL outcomes. See [how these markers are bounded](#writing-after-a-rejection).

The [native wire tests](../../../pbrs-grpc/tests/policy_retry.rs)
interrupt a burst partway through a 128 KiB envelope. The replacement
sends the retained bytes before messages that left the queue but had
yet to be encoded. A third attempt must also replay input added after
the first rejection. Separate cases check a one-slot queue, cancellation,
deadlines and a producer failure queued during backoff.

## What the probe observes

- The [Rust driver](native.rs) uses `Channel::bidi`. The [Go driver](peer.go)
  uses `ClientConn.NewStream`. The [Python driver and server](probe.py)
  use `grpc.aio`. All run `/oracle.Input/Bidi` over cleartext HTTP/2 on
  loopback with an eight-second timeout. The policy allows two attempts
  for `UNAVAILABLE` with 25 ms initial and maximum backoff. Controls pass
  an empty service config. Timing and throughput are outside this test.
- The first request contains `a`. A separate TCP socket releases `b` only
  after the server reads `a`. In closed cases the server also waits for EOF.
  In open cases the client keeps the sender until the terminal result.
  A forwarding socket checks the complete request DATA bytes on each
  stream, including both gRPC envelopes. It checks request END_STREAM
  before the first response in closed cases and its absence in open cases.
  The same connection carries all attempts for a case. The server checks
  that `grpc-previous-rpc-attempts` is absent first and exactly `1` on retry.
- The relay records response HEADERS, nonempty DATA and final HEADERS with
  END_STREAM (`terminal`). A trailers-only error has just the last event.
  The server waits for a client acknowledgement of the `x-stage: open`
  header or the `early` reply before failing those controls. `published`
  records these application-visible markers and any `ok` reply. There are
  no sleeps to infer publication.
- `initial` records each API separately. Rust returns a call error before
  exposing a stream for trailers-only failure. In both committed controls
  Rust returns a stream and the error comes from reading it. Go reports
  whether `Header()` yielded a nil map. Python reports whether
  `initial_metadata()` contained application metadata. An empty metadata
  collection alone cannot distinguish trailers-only from unmarked headers.
  The relay supplies that distinction. The probe does not time internal
  commitment or the first availability of an empty metadata collection.

[A6 commitment and buffering](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#when-retries-are-valid)
explains why receiving ordinary headers rules out another attempt.
[Previous-attempt metadata](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#exposed-retry-metadata)
lets the handler distinguish executions. This comparison covers small
messages and one retry. Buffer limits, compression, concurrent
cancellation, TLS and other SDKs remain outside the peer comparison.

## Writing after a rejection

**Earlier behavior at GF-07e · December 12, 2026.** A successful send can leave the server
unaware of the message. The [Rust client at `a409458`](https://github.com/mingley/pure-protobuf/tree/a409458bbe1cb17ff995b00f291334f8c0e5dd2a)
accepted two of five third writes after a trailers-only failure crossed
the relay. The handler read just `a` and `b` in all five calls.

We kept the sender open. After the relay forwarded the first server's
`UNAVAILABLE` trailers, a control socket released the client to send
`c` and finish writing. The response reader ran concurrently. Here are
the five [captured calls](between.jsonl) per client without prior response
headers. Counts describe this capture. Scheduling can change them.

| Client | Write of `c` | Handler reads | Write markers compared with replacement HEADERS | Final result |
| --- | --- | --- | --- | --- |
| pbrs-grpc | 2 accepted, 3 cancelled | `ab` | No replacement | 5 UNAVAILABLE |
| grpcio | 5 accepted | `ab` then `abc` | 5 starts before, 5 returns after | 5 OK |
| grpc-go | 5 accepted | `ab` then `abc` | 5 starts before, 2 returns before, 3 returns ambiguous | 5 OK |

Each replacement carried `grpc-previous-rpc-attempts: 1`, delivered
`a`, `b`, `c` exactly once each in that order, and reached request EOF
before replying `ok`. In two Go calls, the relay also saw `c` on the first
stream after the terminal headers. The first handler had already stopped
reading. The transcript separates API acceptance (`write`), complete
request envelopes at the relay (`wire`) and handler reads (`messages`).
The request events `c` and `end` mark the first bytes of the third
envelope and END_STREAM in the ordered frame trace.

**Committed control.** The server waited for the client to acknowledge
`x-stage: open` before sending the same error. All 15 calls stopped after
one attempt. Rust accepted all five writes locally and Go returned EOF on
all five. Both returned UNAVAILABLE. In these five Python calls the write
raised INTERNAL. The response reader saw INTERNAL four times and
UNAVAILABLE once. After joining the writer, `call.code()` reported
INTERNAL in all five. The handler called `abort(UNAVAILABLE)` in every
case. The Python result describes this race in grpcio 1.84.0.

**How to read the timing.** All participants ran on the same Linux host.
The client sampled its monotonic clock after receiving permission to send
`b` and before sending it. That origin falls between release of `b`
(relay time zero) and handler receipt (`received_b`). For a client elapsed
time `t` immediately before or after the call to send `c`, the relay-time
bounds in nanoseconds are `max(release_c, t)` and `received_b + t`.
[The checker](between.py) compares both bounds to the relay reading the
nine-byte frame header for the replacement request. Overlap or equality
is ambiguous. This does not reveal when an SDK processed the rejection,
entered backoff or transmitted headers. The gate confirms only that the
relay wrote and drained the rejection before authorizing the third write.

## Replay the comparison

From the repository root, Python alone can validate the saved transcripts.

```sh
python3 -B docs/evidence/grpc-a6-bidi-replay/replay.py
python3 -B docs/evidence/grpc-a6-bidi-replay/between.py
python3 -B docs/evidence/grpc-a6-bidi-replay/between.py --results docs/evidence/grpc-a6-bidi-replay/between-open.jsonl
python3 -B docs/evidence/grpc-a6-bidi-replay/test_between.py
```

To repeat on a checkout, use Linux x86-64, CPython 3.12.14, Rust 1.100.0,
protoc 35.1 and Go 1.27.4. The [Go module](../grpc-a2-dns-20261208/go.mod)
pins grpc-go `v1.85.0-dev.0.20260917225854-dd51b1c90aaf` and protobuf
v1.36.12. The [consumer builder](../grpc-a6-pushback-20261207/build_native.py)
verifies Rust dependency versions and checksums against the workspace lock.
Use the checkout containing this report for the current behavior. To
recheck the original failure, point `source` at a checkout of `044eb55`
and set `expected=native`. For the intermediate behavior at `2e792fa`,
set `expected=native-complete`. Keep the drivers from this report.

```sh
set -eu
repo=$PWD
ev=$repo/docs/evidence/grpc-a6-bidi-replay
source=$repo
expected=native-open
work=$(mktemp -d)
printf '%s\n' 'grpcio==1.84.0 --hash=sha256:b44f0a0fc7bc6677d38cc80bca1a32814ce6c8f200fb8b3c1a61c9d77eaefbf3' > "$work/requirements.txt"
python3.12 -m pip install --no-deps --only-binary=:all: --require-hashes \
    --target "$work/wheel" -r "$work/requirements.txt"
export PYTHONPATH="$work/wheel"
build=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
(cd "$source" && python3.12 -B "$build" --source "$ev/native.rs" "$work/native")
(cd "$repo/docs/evidence/grpc-a2-dns-20261208" && \
    go build -mod=readonly -o "$work/grpc-go" "$ev/peer.go")
for peer in native grpcio grpc-go; do
    driver="$work/$peer"
    if [ "$peer" = grpcio ]; then driver=grpcio; fi
    python3.12 -B "$ev/probe.py" "$driver" > "$work/$peer.jsonl"
    reference=$peer
    if [ "$peer" = native ]; then reference=$expected; fi
    diff -u "$ev/$reference.jsonl" "$work/$peer.jsonl"
done
python3.12 -B "$ev/between.py" --capture "$work/native" "$work/grpc-go" > "$work/between.jsonl"
python3.12 -B "$ev/between.py" --results "$work/between.jsonl"
(cd "$source" && cargo test --locked -p pbrs-grpc --test rpc --test gaps \
    --test policy_retry --test streaming_final_status --test retry_safety)
```

The `--results` report groups fresh results by observed outcome and timing.
Compare handler order and attempts with the saved table. Exact times and
race counts vary. Each RPC has an eight-second deadline, and each case
has a fifteen-second harness timeout.

The five Rust suites passed 138 tests at `76e29e5`, 133 at `2e792fa`
and 128 at `044eb55`. All ten [bidirectional wire tests](../../../pbrs-grpc/tests/policy_retry.rs)
passed on both Rust 1.85.0 and 1.100.0. They cover input closed before
polling, a live one-slot queue, byte-identical compressed replay, a blocked log callback,
request cancellation under flow control, limits, throttling, pushback,
deadline expiry and early responses. These are native tests. The two
peer comparisons use the public drivers above.

To check just the new behavior locally, run these commands from the root.

```sh
cargo test --locked -p pbrs-grpc --test policy_retry bidi_
cargo test --locked -p pbrs-grpc --lib live_replays_share_storage_until_ordinary_headers
cargo test --locked -p pbrs-grpc --features tower --test tower_client
```
