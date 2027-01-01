# Budget memory for a gRPC service

<a id="grpc-resource-budgets"></a>

Set connection, RPC, message and queue limits before accepting traffic. Give
each call a deadline. Then test with readers that pause and writers that never
finish. **A byte budget alone cannot bound process memory.**

New to these settings? Start with the
[production checklist](guides/production-service.md). It says which ones to
choose first.

## On this page

- [Default limits](#1-default-limits)
- [What owns each buffer](#2-buffer-ownership)
- [Estimate memory](#3-a-practical-memory-model) for connections, streams and retries
- [What happens at a limit](#4-admission-and-overload)
- [HTTP/2 windows and frames](#5-http2-flow-control-and-framing)
- [Example configurations](#6-choose-and-validate-deployment-limits)
- [Check recovery under load](#7-check-recovery-under-load)

## 1. Default limits

The native [server and channel settings](../pbrs-grpc/src/config.rs) and
[message limits](../pbrs-grpc/src/limits.rs) apply to all four RPC shapes.

| Control | Default | Scope |
|---|---|---|
| `max_concurrent_connections` | Unlimited | Accepted server connections |
| `max_concurrent_rpcs` | Unlimited | One serving invocation or client channel |
| `max_concurrent_streams` | 256 | Peer-initiated HTTP/2 streams per connection |
| `max_decoding_message_size` | 4 MiB | Both the received payload and its decompressed size |
| `max_encoding_message_size` | Unlimited | One serialized message before compression |
| `byte_budget` | Unlimited | Selected outbound charges across users of one tracker |
| `max_send_buffer_size` | 1 MiB | Buffered HTTP/2 DATA per stream, see [larger messages](#queue-room) |
| `initial_connection_window_size`, `initial_stream_window_size` | 16 MiB, 8 MiB | Receive credit across the connection and on each stream |
| `max_frame_size` | 1,088 KiB | One inbound HTTP/2 frame payload |
| `max_header_list_size`, `header_table_size` | 16 KiB, 4 KiB | Decoded header list and HPACK dynamic table |
| `ChannelConfig::stream_buffer` | 16 messages | Outbound client-streaming or bidirectional request queue |
| `connect_timeout`, `handshake_timeout` | 20 s | Whole client dial, each server TLS and HTTP/2 handshake stage |
| `timeout` | None | RPC deadline imposed by the server or channel |
| `max_connection_age_grace` | 10 s | Time allowed to drain an established connection |

## 2. Buffer ownership

### 2.1 Buffers and limits

Budget for a complete outbound message even when the send buffer is small.
The [writer](../pbrs-grpc/src/wire/send.rs) can split a large message into
chunks as credit arrives. A stalled reader can leave the original allocation
live. A receiver may need to buffer a fragmented message while reassembling
it. Compressed input can coexist with decoded output and decoder state.

A gRPC message has a five-byte prefix in addition to the serialized payload.
Include protobuf tags and lengths when choosing the payload cap. The reader
checks the claimed length before growing storage to match it. A size violation
returns `RESOURCE_EXHAUSTED`. A server checks the encoding limit while
draining its response queue. Read through final status to detect a failure
after earlier messages have arrived.

Use `MessageLimits::with_max_compression_frames` to limit decoder setup work.
The default is 1,024 compressed frames per message, including empty gzip
members and skippable Zstd frames. With `zstd` enabled, `with_max_zstd_window`
separately caps history at 8 MiB by default. Lifting the decoding cap
preserves both controls. `MessageLimits::unlimited()` removes byte and
frame-count limits and leaves the backend's 100 MiB Zstd history limit.

### 2.2 The backing buffer retention hazard

A small `Bytes` slice can keep an entire network allocation alive. Count each
shared allocation once, at its retained capacity. Copy a small field into
independent storage when caching the original allocation would be expensive.
You can [share the same bytes](zero-copy.md#things-to-know) across threads.

## 3. A practical memory model

### 3.1 Size connections, streams and queues

Measure idle runtime memory first. A TLS connection whose peer stops reading
can hold about 50 KiB of encrypted output. One that is receiving in bulk uses
a 128 KiB read buffer, which is freed when the socket is empty. Add measured
TLS and HTTP/2 state per connection, stream state and queued bytes per open
stream, then handler state, messages and replay storage per active RPC.
Include application caches and allocator retention. Measure kernel socket
memory separately from process RSS.

Bound server producers with `Streaming::channel(capacity)`. Four queued
256 KiB messages on each of 100 streams can retain 100 MiB of payload alone.
Count any batch already being encoded and items still held by producers.
Native [received streams](../pbrs-grpc/src/stream.rs) decode on the reading
task. A reader that stops polling eventually stops returning HTTP/2 credit.

The [idle compression caches](../pbrs-grpc/src/workspace.rs) each allow
4 MiB per allocation and 16 MiB per process. One holds decoded storage. The
other covers large encode scratch and reusable compressed output.
Allow separately for active buffers, codec state and up to 64 KiB of small
serialization scratch per outbound stream. A full cache skips reuse.

### 3.2 Retry and replay storage

A [retry policy](service-config.md#63-replay-byte-budget-rt-06) can retain
one unary or server-streaming request across backoff. The transmitted payload
budget is the finite encoding limit or 4 MiB when unset. Framing is additional.
Eligible client-streaming and bidirectional calls apply that budget across
messages. They also share a 16 MiB replay limit across channel clones,
including framing and reserved frame slots.

An otherwise valid first send can proceed even when replay storage runs out.
That call cannot retry. Unconfigured transparent retry and hedging have no
4 MiB fallback. Allow for concurrent attempts, shared backing and retained
binary logs. See the [retry contract](retry-contract.md).

## 4. Admission and overload

| Exhausted limit | What happens |
|---|---|
| Server connection slots | The accept loop drops the new socket before spawning a TLS or HTTP/2 handshake task. |
| HTTP/2 stream slots | A compliant peer waits for an available slot on the connection. |
| Server RPC slots | A native request receives trailers-only `RESOURCE_EXHAUSTED` (8), `too many concurrent RPCs`. The handler never runs, although HTTP/2 may already hold DATA. |
| Client RPC slots | The call fails locally with `RESOURCE_EXHAUSTED` before opening a stream. |
| Byte permits | The charge fails with `RESOURCE_EXHAUSTED`. Serialization or handler work may already have occurred. |

One [serving invocation](../pbrs-grpc/src/server/accept.rs) shares connection
and RPC slots across all its listeners, including `serve_per_core`. Any shard
can use all available slots. Each `serve_connection` call has its own RPC cap
and bypasses connection admission. Use `serve_with_incoming` for a shared cap
across custom connections. [Tower `RouterService` clones](../pbrs-grpc/src/tower_server.rs)
share one RPC cap even though each request uses a separate in-memory connection.

Set `Channel::max_concurrent_rpcs` before cloning. Clones share slots across
the pool. Reapplying the setter creates a new budget for the returned channel.
Each channel from `connect_per_core` has its own pool and limit. Drop received
streams after reading trailers to release their slots, even after EOF or error.

A peer's stream limit does not cap the number of callers waiting to send.
The [client registry](evidence/scheduling-20261219/admission-queue/indexed/)
releases canceled tasks immediately and keeps reusable storage up to the
connection's peak waiter count. Set a client RPC cap and deadlines to
bound queued work. A capacity change wakes all live waiters. Their order
can change after cancellation.

A zero connection cap refuses every new connection. A zero RPC cap or
stream queue depth becomes one. These three settings saturate at Tokio's
`Semaphore::MAX_PERMITS`.

### Independent send buffers and byte budgets

Use `.byte_budget(bytes)` on `Server`, `Router` or `Channel`, or attach a shared
`ByteBudgetTracker` with `.with_byte_budget_tracker(tracker.clone())`.
Changing the send buffer preserves any attached tracker and creates no byte
limit. Set one explicitly if upgrading from a version that inferred it. Allow
enough charged bytes for whole frames and batches.

<a id="queue-room"></a>
The transport caps the per-stream queue at 2,147,483,647 bytes. It tries
to queue a whole write first. If space runs out, the sender waits until the
queue can hold the whole write. An empty queue also takes a whole write of up
to three times its size, or 1,088 KiB if that is less. The writer then keeps
its byte permit until what is left fits the queue. Larger writes go out in
pieces. The peer's window and frame limits can also split an accepted write
into multiple DATA frames.

A connection reuses buffers for large messages:

- While a peer sends DATA frames of 16 KiB to 1,088 KiB, it keeps up to four
  released read buffers, about 4 MiB in total at most. It drops them once no
  streams are open and input stops.
- For uncompressed stream messages of 256 KiB or more, it keeps up to 4 MiB of
  written output buffers. Once no streams are open it keeps at most one, of up
  to 1,088 KiB.

On Linux, a plaintext connection that receives in bulk lets up to 128 KiB wait
in the kernel before it wakes. The last bytes of a long transfer can arrive
about 2 ms later because of that. Inside a DATA frame of 128 KiB or more it
waits for the rest of the frame, or 512 KiB if that is less. That delays no
message. Connections with adaptive windows, or with a receive window below
1 MiB, never wait.

Native send permits can return as soon as HTTP/2 queues data. Native receive
buffers are uncharged. `allocated()` and `is_quiescent()` report charged bytes.
Check `active_byte_permit_tokens()` separately for live permits, including
zero-byte permits. Dropping a permit releases its bytes. `BytePermit::forget`
leaves them charged. `peak_allocated()` and `peak_active_byte_permit_tokens()`
include warmup and all tracker clones. Read them after acquisitions settle.

## 5. HTTP/2 flow control and framing

The default 8 MiB stream window leaves 8 MiB of connection credit for
other calls if one stream stops reading. Multiple unread streams can
still exhaust the shared 16 MiB. Released credit can be reused while
a handler still holds decoded data.
`adaptive_window(true)` overrides both fixed targets. The connection then has
`adaptive_window_max_size`, 16 MiB by default. Each stream starts at 65,535
bytes and grows to at most half of that.
HTTP/2 starts each connection with 65,535 bytes of credit even if the configured
target is smaller.

If you see `ENHANCE_YOUR_CALM` with `too_many_data_frames`, check DATA
sizes and consumption. On tracked streams, nonempty non-final DATA below
256 payload bytes costs `256 - size` units from a connection budget. By
default the budget is half the connection window, and at least 25,600 units
or 256 units for each of up to 1,024 concurrent streams. The default limits
give 8,388,608 units. Larger non-final DATA restores `size - 256` units up to the cap.
Queued and discarded frames share this budget. Reading or clearing a queue
returns queued charges. A small read can also repay discarded charges.

On December 31, a release server on x86-64 Linux held about 3.2 MiB of
resident memory per connection with the default small-DATA budget full. The
flood was 32,895 unread one-byte frames over 32 streams, in 324 KiB of
traffic. The figure held at 100 and 500 connections, where the process
peaked at 319 and 1,562 MiB including the test clients. Padding the frames
to 257 bytes changed nothing. The same connection could already hold 21 MiB
in 256-byte frames, which cost no units and stop only at the 16 MiB window.
Lower the connection window or the connection count to reduce that total.

Server requests can consume this budget even when the application
payload is empty. A [two-reply request](evidence/server-readers-20261222/method.md#separating-the-data-budget-from-flow-control)
uses 13 bytes on the wire before HTTP/2 framing. A non-final DATA frame
of this size costs 243 units. A 25,600-unit budget holds 105 of them
without reads. That was the fixed default before it followed the window,
and 150 concurrent small calls could exceed it. Sending the same request with `END_STREAM` on
its DATA frame avoids this charge. Check the sender's frame boundaries
and the number of queued requests before raising `ServerConfig::data_frame_budget`.

Default clients reserve up to 1,024 small response events per connection,
one per stream. Reading an event or clearing the queue returns the slot.
At an explicit 25,600 units, two [73-byte replies per stream](evidence/scheduling-20261219/admission-queue/indexed/CHECKS.md#two-unread-replies),
can still close the connection after 140 unread second frames. Trailers
alone do not release queued charges.

When queued DATA takes the default client below a quarter of its budget, the driver
[gives readers a turn](evidence/scheduling-20261219/readers/). It tries
again as the balance falls below successive powers of two. Without
replenishment the yields are logarithmic in the budget. Reads and large frames can
let the balance cross a threshold again. The runtime may poll the driver
first, so active readers can still hit the same limit.
Calling `ChannelConfig::data_frame_budget` disables the reserve and these
yields at any value. Servers use neither. Empty non-final DATA has a separate lifetime
cap of 100 per connection. Untracked DATA above the local GOAWAY cutoff
bypasses these framing checks. Connection flow control still applies.

The [default reset limits](../pbrs-grpc/src/config.rs) are 20 remote resets
awaiting acceptance and 1,024 local protocol-error resets. Exceeding either
closes the connection. The endpoint remembers up to 50 locally reset IDs for
one second, evicting the oldest first.

## 6. Choose and validate deployment limits

### 6.1 Start with a bounded service

Choose concurrency from measured peak memory and latency. Leave room for
health probes, retries and slow clients. This example limits each message
to 256 KiB while allowing the writer to use a smaller send buffer.

```rust
use pbrs_grpc::{Router, ServerConfig};
use std::time::Duration;

let config = ServerConfig::new()
    .max_concurrent_connections(10)
    .max_concurrent_rpcs(50)
    .max_concurrent_streams(16)
    .initial_connection_window_size(64 * 1024)
    .initial_stream_window_size(32 * 1024)
    .max_send_buffer_size(32 * 1024)
    .max_decoding_message_size(256 * 1024)
    .max_encoding_message_size(256 * 1024)
    .timeout(Duration::from_secs(5));
let router = Router::new().config(config).byte_budget(8 * 1024 * 1024);
```

This budget can cover 31 simultaneous uncompressed unary replies of exactly
256 KiB. A 32nd charge would exceed 8 MiB because each prefix adds five bytes.
The [production example](../examples/greeter/src/production.rs) also shows
how to set metadata limits, handshake timeouts and queue depths.

### 6.2 Internal service

The [fairness profile](../rpc-bench/scenarios/fairness.json) allows up to
200 connections and 2,000 RPCs. It sets a 4 MiB connection window, a 1 MiB
stream window, a 1 MiB send buffer and 4 MiB message limits in both directions.
These are load-test inputs. Repeat the test with your own TLS, allocator,
compression, payloads and concurrency before choosing a memory limit.

## 7. Check recovery under load

### 7.1 Cancellation

Drop unfinished client calls and response streams to signal cancellation.
Stop producers when `StreamSender::send` fails. While waiting for more work,
select on `StreamSender::closed` or `Request::cancelled`. Join tasks spawned
by the application. A completed handler can still have outstanding work.

### 7.2 Graceful shutdown

Mark the service unready and allow traffic to move before signaling shutdown.
The server stops accepting, interrupts pending handshakes and signals live
connections to send GOAWAY. At grace expiry it closes stalled connections and
drops their admitted futures and permits. Allow for scheduling and application
cleanup in the process termination deadline. See the
[shutdown example](guides/production-service.md#graceful-shutdown).

### 7.3 Fairness, overload and cleanup checks

Run `cargo test --locked -p pbrs-grpc --test resource_bounds --test lifecycle`.
The [loopback tests](../pbrs-grpc/tests/resource_bounds.rs) use nearest-rank
p99. For 32 calls that is the slowest call. The maximum post-admission server
delay must stay below 100 ms for the fairness probes.

| ID | Required outcome |
|---|---|
| F-1 | All 32 small RPCs succeed in each fairness scenario, including combined load. |
| F-2 | Under bulk or combined load, small-call p99 stays below 500 ms. |
| F-3 | Maximum scheduling lag, client pool wait and server post-admission delay each stay below 100 ms under those loads. |
| F-4 | Fast calls alongside a slow reader or writer have p99 below 200 ms. |
| F-5 | Legitimate calls during a reset storm have p99 below 300 ms. |
| F-6 | Active calls alongside idle peers have p99 below 200 ms. |
| O-1 | All 24 calls offered to a full server receive explicit RPC-limit errors, p99 below 500 ms. Client-side rejection opens no stream. |
| O-2 | All eight calls after release succeed, p99 below 500 ms and maximum server scheduling delay below 100 ms. |
| O-3 | A full byte budget rejects explicitly. Releasing permits restores admission under mixed sizes and compression. |
| C-1 | Cancellation, peer resets and encoding failures return byte charges to baseline. |
| C-2 | Dropping a call releases its client slot. [Lifecycle probes](../pbrs-grpc/tests/lifecycle.rs) verify admission recovers after stream cancellation. |
| C-3 | With 150 ms grace, both blocked-upload and unending-stream shutdowns take under 1,200 ms. The unending stream gets at least 100 ms. |
| C-4 | Shutdown during a stalled preface completes in under 600 ms. |
| C-5 | An unending upload with a 120 ms timeout returns `DEADLINE_EXCEEDED`. Subsequent shutdown takes under 300 ms. |

Once traffic stops, check for zero charged bytes, zero live byte permits,
no active streams and successful admission of a probe call. Compare the exact
byte peak with the configured budget. Sampled bytes can miss peaks. The
fairness tests record RSS separately. RPC slot occupancy has no public gauge.

### HTTP/2 resource checks

The [December 18, 2026 diagnostics](benchmarks/resource-checks.csv) ran on
a shared x86-64 Linux host with debug builds, two Tokio workers, 1 GiB of
address space and 128 file descriptors. Both requested 30 seconds with seed
`20261002`.

| Workload | Recorded outcome |
|---|---|
| Reader paused for 60 ms, 128 replies of 2 KiB, 1 KiB stream window, 300 ms deadline | `DeadlineExceeded` in cycle 6 at `770d5d517` and cycles 12, 6, 11 and 36 at `93b65c91e`. A separate 5 ms sampler coincided with one 67-cycle pass. See the cause below. |
| Mixed payloads, TLS, gzip and faults, 3 s deadline | Nine cycles passed at `93b65c91e`. Both endpoints released tracked bytes and permits at each drain. |

The [December 19 repeats](evidence/scheduling-20261219/README.md#slow-readers)
use the same deadline and process limits in debug and release. Each profile
has two reader runs and a separate mixed run. The reports retain command
lines, compiler versions, executable hashes and every recorded drain.

The [December 22 checks](evidence/status-trailers-20261222/#verification)
reproduced the timeout on d5af1cd1d in cycle three. The identical binary
then finished 136 cycles at the same 300 ms deadline. The independent
mixed resource test finished 18 cycles.

The December 31 investigation points to CPU contention on the host. After
the pause, the reader needs about 257 credit exchanges of 1 KiB in 240 ms.
Each one crosses the reader, both connection drivers and the producer.
Uncontended debug cycles took 28 ms at the median and 54 ms at most.
Release runs finished about 9,700 cycles, with 3.6 ms the longest gap
between replies. With 24 test processes on four CPUs, 23 missed the deadline
in their first cycle. They had received 100 to 117 of 128 replies and no gap
exceeded 12 ms, so the exchange was slow throughout and never stalled. The
[failing December 22 report](evidence/status-trailers-20261222/#verification)
agrees: its independent 50 ms sampler slipped past 53 ms in 21.7% of
intervals, against at most 7% in passing reports. The older failures did not
record reply progress, so for them this remains an inference. A failure now
prints `run_queue_wait_us`, the time threads spent waiting for a CPU. Compare
it with `longest_gap_us` before suspecting the engine.

Run from a clean Linux checkout using Rust 1.100. For the published inputs
use [7d65afde](https://github.com/mingley/pure-protobuf/commit/7d65afde2f2a774a9d754d0404891ae4949841eb).

```sh
rev=$(git rev-parse HEAD)
run=$(mktemp -d)
for profile in debug release; do
  for repeat in 1 2; do
    python3 scripts/current-h2-soak.py --source "$rev" --build-profile "$profile" \
      --duration 30 --output "$run/reader-$profile-$repeat"
  done
  python3 scripts/grpc-resource-campaign.py --source "$rev" --build-profile "$profile" \
    --duration 30 --output "$run/mixed-$profile"
done
```

The [24-hour campaign](resource-campaign.md) and [longer qualification](ROADMAP.md)
remain open. Preserve failed runs. Record any decision to change a test bound
before rerunning.
