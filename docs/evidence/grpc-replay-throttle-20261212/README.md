# Can one large request affect retries on the next call?

Yes, if both calls share a channel with `retryThrottling` enabled. A request
can fit the [send limits](../../service-config.md#63-replay-byte-budget-rt-06)
and still be too large to keep for a second attempt. The native client
sends it once. If the server immediately rejects it with a listed status,
negative pushback or both, that failure costs one token. A request rejected
locally before dispatch costs none.

For a channel with more than one call in flight, see the
[three-client comparison](#overlapping-a-large-and-a-small-call) and its recovery checks.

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
[A6 failure criteria](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#throttling-retry-attempts-and-hedged-rpcs)
even when replay storage runs out. grpcio allowed more sends in that case.
The observations establish a difference in behavior without identifying
how grpcio accounts for the failure internally.

The [Rust tests](../../../pbrs-grpc/tests/policy_retry.rs) also cover a small
request that grows past the cap during gzip compression. They check byte
permit release and retry counters. A separate control rejects an oversized
request before dispatch. These checks cover sequential calls before ordinary
response headers. See the [post-commit checks](../grpc-a6-stream-throttle-20261207/README.md) for calls that receive ordinary headers.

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

## Overlapping a large and a small call

**A large failure can leave less room for the next retry on a native
channel.** At [GF-07am](https://github.com/mingley/pure-protobuf/commit/e09070d81f5204c2b5f36521ea173501e1f5bbde),
the serial [Go client](peer.go) matched [grpcio](grpcio.jsonl) on all
ten rows above. The [native client](native.rs) still matched the
[post-fix results](native-after.jsonl). We then repeated the comparison
with a second call in flight on each client's channel.

### How many times did the next call reach the server?

Each column counts starts of a small failing unary call, including its
initial attempt. The large request was 4 MiB plus one byte. A large
unary request and a large request for a server stream gave the same
counts. The [36 saved rows](overlap.jsonl) cover both RPC shapes.

| Large call outcome | Limit | Native | grpc-go | grpcio |
| --- | --- | ---: | ---: | ---: |
| `UNAVAILABLE` | 4 MiB replay | 2 | 3 | 3 |
| `INVALID_ARGUMENT` with `-1` pushback | 4 MiB replay | 2 | 3 | 3 |
| `UNAVAILABLE` with `-1` pushback | 4 MiB replay | 2 | 3 | 3 |
| `INVALID_ARGUMENT` alone | 4 MiB replay | 3 | 3 | 3 |
| `UNAVAILABLE` with `-1` pushback | 8 MiB replay | 2 | 2 | 2 |
| Local `RESOURCE_EXHAUSTED` | 4 MiB **send** | 3 | 3 | 3 |

The [server](overlap.py) waits until both the large request and a
three-byte unary request reach their handlers. It rejects the small one
with `UNAVAILABLE` and `-1` pushback. The large one gets the response in
the table. Both return errors in trailers-only responses. Either can
finish first. Each gets one handler start. The local control skips the
barrier and adds `RESOURCE_EXHAUSTED` to the retryable codes. The large
request never reached a handler in that control.

### Read the retry budget from the next call

1. Start with six tokens. The small refusal costs one. Once both calls
   finish, a successful small call restores one. Under the
   [native accounting rules](../../service-config.md#8-throttling)
   that leaves five if the large failure qualified, six otherwise.
2. Send a small unary call that always fails with `UNAVAILABLE`. A retry
   needs more than three tokens after the latest failure. Starting with
   five tokens gives two sends, six gives three. A double charge would
   give just one. The attempt limit is four so it cannot explain the
   observed cutoff.
3. After two more successful calls, repeat the failing probe. All three
   clients reached the server **twice** in every recovery check.

Each row uses a new channel. For each shape and outcome all three clients
use the same grpcio listener in turn. The driver checks the status and
request contents. An empty header sequence (`[]`) means no handler saw
the call. `[null, "1"]` means the first request omitted
`grpc-previous-rpc-attempts` and one retry supplied `1`. The driver also
checks that the three successful calls each arrived once.

For the first three table rows the native sequence started nine handlers
and delivered 4,194,329 request bytes. Each official client started ten
and delivered 4,194,332 bytes. The local control delivered only 27 bytes
across nine small requests. These counts cover protobuf payloads at
handlers. They exclude framing, response bytes and client work that never
reached a handler.

The counts show the combined effect of both calls. The serial and 8 MiB
controls help isolate the effect of replay space. At the pinned Go
revision, [exhausting replay space commits the call](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L1048-L1058)
and [committed calls leave the retry check early](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L806-L814).
The results do not establish how grpcio tracks tokens internally.

### Reproduce the three-client comparison

From the repository root, use the [pinned grpcio 1.84.0 wheel](../grpc-a6-hedge-throttle-20261207/README.md#replay)
on `PYTHONPATH`. The run used Linux x86-64, CPython 3.12, Rust 1.100.0,
protoc 35.1 and Go 1.27.4 with [grpc-go `dd51b1c90aaf`](../grpc-a2-dns-20261208/go.mod).
Go uses [MaxRetryRPCBufferSize](https://pkg.go.dev/google.golang.org/grpc#MaxRetryRPCBufferSize).
The [native overlap driver](overlap.rs) and grpcio use the settings
described above.

```sh
set -eu
ev=$PWD/docs/evidence/grpc-replay-throttle-20261212
build=$PWD/docs/evidence/grpc-a6-pushback-20261207/build_native.py
work=$(mktemp -d)
python3.12 -B "$build" --source "$ev/native.rs" "$work/native"
python3.12 -B "$build" --source "$ev/overlap.rs" "$work/overlap"
(cd docs/evidence/grpc-a2-dns-20261208 && go build -mod=readonly -o "$work/go-client" "$ev/peer.go")
python3.12 -B "$ev/probe.py" "$work/native" > "$work/native.jsonl"
cmp "$work/native.jsonl" "$ev/native-after.jsonl"
for official in grpcio "$work/go-client"; do
    python3.12 -B "$ev/probe.py" "$official" > "$work/official.jsonl"
    cmp "$work/official.jsonl" "$ev/grpcio.jsonl"
done
python3.12 -B "$ev/overlap.py" "$work/overlap" "$work/go-client" > "$work/overlap.jsonl"
cmp "$work/overlap.jsonl" "$ev/overlap.jsonl"
```

Three repeated runs matched the saved output exactly. As a negative
control, lowering `maxTokens` to four in the driver made both native
`listed` cases fail their checks with one probe start instead of two.
Sustained outage load, jitter, admission delays and recovery time remain
unmeasured. This local check measures retry behavior only.
