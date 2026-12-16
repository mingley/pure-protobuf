# First replies after HTTP/2 delivery

**On all 18 slow pbrs calls flagged by [RX-10t](../rx-10t/reader/README.md),
over half the first-reply latency elapsed after the full reply reached
the client’s HTTP/2 stream queue.** The median lower bound was 82.90%
in the first capture and 81.83% in the repeat. The next measurement
should separate receiver wake and polling from message decoding.

[First capture](results.json) · [Repeat](repeat.json) · [Replay](#replay)
· [Server deferrals](deferred/README.md) · [Endpoint results](../../benchmarks/README.md#grpc-with-the-same-codec)

## How much delay remained?

RX-10u reuses both RX-10t captures from December 16, 2026. Each client
used the same pbrs transport and Prost codec with one plaintext connection,
eight calls in flight, eight server response slots and four 1 KiB replies.
From each traced launch, keep the 21 slowest first replies out of 2,048.
Exclude the first eight stream IDs and put handlers deferred by the pbrs
server in a separate group. Tonic has no matching deferral marker.

| Server and capture | Selected | Over half after frame read | Over half after queue delivery, proved | Also proved by another RPC |
| --- | ---: | ---: | ---: | ---: |
| pbrs, first | 34 | 9 | 9 | 9 |
| pbrs, repeat | 62 | 9 | 9 | 7 |
| Tonic, first | 88 | 6 | 5 | 2 |
| Tonic, repeat | 79 | 7 | 3 | 1 |
| pbrs deferred, first | 73 | 1 | 1 | 1 |
| pbrs deferred, repeat | 48 | 3 | 3 | 3 |

The last two columns count strict lower bounds. A call outside either
count could also have waited. Among the nine qualifying pbrs calls per
capture without handler deferral, the median lower bounds were
846.80 µs and 1,154.36 µs respectively. That covers a median of at least 97.14%
and 97.93% of the interval from frame read return to first decode.

## Why the next socket read provides a bound

1. Find the DATA frame containing the last byte of the first complete
   gRPC message by stream ID and wire length. Its final read can span
   other frames. The connection uses a [plain TCP stream](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/pbrs-grpc/src/client/pool.rs#L1814-L1829).
   Tokio 1.53.1 returns on a successful read in `src/io/poll_evented.rs`.
   In tokio-util 0.7.19, `src/codec/framed_impl.rs` attempts to decode
   buffered data before reading more. The [frame decoder](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/pbrs-grpc/src/h2_backend/codec/framed_read.rs#L567-L591)
   returns each complete frame immediately.
2. The [connection loop](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/pbrs-grpc/src/h2_backend/proto/connection.rs#L417-L425)
   processes each DATA frame synchronously. The [receive path](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/pbrs-grpc/src/h2_backend/proto/streams/recv.rs#L1000-L1021)
   enqueues payload and calls [notify_recv](https://github.com/mingley/pure-protobuf/blob/525860a3da24bd3d6e6dfd247827aec976c593e3/pbrs-grpc/src/h2_backend/proto/streams/stream.rs#L457-L461)
   before the next read. The observer timestamps entry to that next
   successful read. The earlier reply was therefore already queued
   or consumed by that time. Subtract this entry time from the client’s
   first decoded reply timestamp, flooring the result at zero. With no
   later read the lower bound is zero.
3. Cross-check using only the [older retained records](../rx-10t/reader/BUILD.md).
   A call **started after** the selected frame read needs a later read
   on this same connection to decode its own first reply. The interval
   from that other decode to the selected decode is a looser lower bound.
   It still exceeded half of first-reply latency on 16 of 18 calls.

This argument depends on the pinned reader, single connection and
successful joins. A prefetching reader would need a different proof.
A task is woken only if a waker was registered. The trace does not
time task wake, the next poll, decoder entry or CPU consumption.
A decoded message may also wait before its timestamp is recorded.
The [untraced controls](../rx-10t/reader/README.md#controls) varied
widely. This diagnostic leaves the throughput comparison open.

## Replay

From the repository root with Python 3.11 or newer, run

```bash
d=docs/evidence/rx-10u
python3 -B docs/evidence/rx-10t/reader/check_results.py
python3 -B "$d/test_delivery.py"
python3 -B "$d/delivery.py"
```

The [exporter](delivery.py) rechecked the two original captures against
their compact RX-10t records, including all 147,456 successful RPCs and
49,152 traced stream joins. The supplemental JSON pins the original
archive SHA-256. Each traced launch retains the stream ID and two read
records per selected call. Records list entry and return in nanoseconds
from that call’s start, absolute byte offset and positive byte count.
Failed reads advance no bytes. Offline replay checks the time order,
byte adjacency, stream IDs, peer progress and all 504 selected records.
It cannot reconstruct discarded reads.

To collect new data, run the [RX-10t capture](../rx-10t/reader/BUILD.md)
and keep its `out` directory. Use fresh filenames for each projection.

```bash
d=docs/evidence/rx-10u
for name in results repeat; do
    python3 -B "$d/delivery.py" "$out/$name-raw.gz" "$out/$name.gz" "$out/$name.json"
done
```
