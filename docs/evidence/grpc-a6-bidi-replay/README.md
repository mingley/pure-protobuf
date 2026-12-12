# What can a bidirectional gRPC client retry?

**GF-07d · December 12, 2026 · gRFC A6 remains partial.**
The [native client at `2e792fa`](https://github.com/mingley/pure-protobuf/tree/2e792facce779a386cbacdb046334fea3e339527)
matches grpcio and grpc-go in seven of eight cases. With a two-attempt
policy, all three can now recover if the server reads the complete request
and returns only `UNAVAILABLE` trailers. **Both attempts ran the handler.**
See [how to enable retries safely](../../service-config.md#when-a-bidirectional-call-fails).

| First response | Request sender | [Rust before](native.jsonl) | [Rust now](native-complete.jsonl) | [grpcio](grpcio.jsonl) | [grpc-go](grpc-go.jsonl) |
| --- | --- | --- | --- | --- | --- |
| Trailers only | Closed | 1, UNAVAILABLE | 2, OK | 2, OK | 2, OK |
| Trailers only | Open | 1, UNAVAILABLE | 1, UNAVAILABLE | 2, OK | 2, OK |
| Marked headers, then error | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |
| One reply, then error | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |
| Trailers only, policy removed | Closed or open | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE | 1, UNAVAILABLE |

Each cell gives server attempts and final status. Each “closed or open”
row covers two calls. Only the first case changed since
[GF-07c at `044eb55`](https://github.com/mingley/pure-protobuf/tree/044eb551738dbe5d5ae71ffc57964fd266511d09).
The native client sent `a`, `b` and END_STREAM twice, added
`grpc-previous-rpc-attempts: 1` on the replacement and returned a
stream with one `ok` reply. Five consecutive native captures were
identical. The Python and Go reruns matched their original transcripts.
The [unary-response upload control](../grpc-a6-closed-upload-replay-20261207/README.md)
still matched all six saved results.

**Remaining difference.** When the sender is open, the native client
cannot tell whether more messages will follow. It returns the error.
Both peers replayed the two messages already sent. This probe keeps
the sender open without writing again. GF-07e tracks what happens to
a new write between attempts.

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
messages and one retry. It leaves new writes during backoff, buffer limits,
compression, concurrent cancellation, TLS and other SDKs unverified.

## Replay the comparison

From the repository root, Python alone can validate the saved transcripts.

```sh
python3 -B docs/evidence/grpc-a6-bidi-replay/replay.py
```

To repeat on a checkout, use Linux x86-64, CPython 3.12.14, Rust 1.100.0,
protoc 35.1 and Go 1.27.4. The [Go module](../grpc-a2-dns-20261208/go.mod)
pins grpc-go `v1.85.0-dev.0.20260917225854-dd51b1c90aaf` and protobuf
v1.36.12. The [consumer builder](../grpc-a6-pushback-20261207/build_native.py)
verifies Rust dependency versions and checksums against the workspace lock.
Use the checkout containing this report for the current behavior. To
recheck the original failure, point `source` at a checkout of `044eb55`
and set `expected=native`. Keep the drivers from this report.

```sh
set -eu
repo=$PWD
ev=$repo/docs/evidence/grpc-a6-bidi-replay
source=$repo
expected=native-complete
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
(cd "$source" && cargo test --locked -p pbrs-grpc --test rpc --test gaps \
    --test policy_retry --test streaming_final_status --test retry_safety)
```

The five Rust suites passed 133 tests at `2e792fa` and 128 at `044eb55`.
The five new [wire tests](../../../pbrs-grpc/tests/policy_retry.rs) also
passed on Rust 1.85.0. They cover input closed before polling, a live
one-slot queue, byte-identical compressed replay, a blocked log callback,
request cancellation under flow control, limits, throttling, pushback,
deadline expiry and early responses. These are native tests. Only the
eight cases in the table compare SDKs.

To check just the new behavior locally, run these commands from the root.

```sh
cargo test --locked -p pbrs-grpc --test policy_retry bidi_
cargo test --locked -p pbrs-grpc --lib live_replays_share_storage_until_ordinary_headers
cargo test --locked -p pbrs-grpc --features tower --test tower_client
```
