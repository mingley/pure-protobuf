# Do separate writes delay the next gRPC response?

**Keep the 4 KiB threshold.** Buffering larger responses cut socket calls
at eight slots but failed to improve client throughput and p99 together.

[Server results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Tokio budget](../rx-10j/README.md) ·
[Tested source · 83af17c](https://github.com/mingley/pure-protobuf/commit/83af17c6c29a5597b75e1623f5946dbc2ed82c1d) ·
[Replay](#replay)

## What went on the wire

The [stock capture](writes.json.xz) matched 30,956 write readiness grants
to 30,956 socket calls. Every call accepted all requested bytes. The
server sent four 1 KiB replies per request. Each column covers 8,192 RPCs
on four fresh single connections, with eight requests in flight. Slots
are the capacity of the server's response channel.

| Stock server | 8 slots | 1 slot |
| --- | ---: | ---: |
| Connection polls | 1,529 | 7,103 |
| Accepted bytes including HTTP/2 framing | 34,171,240 | 34,243,519 |
| HTTP/2 frames including connection control | 24,804 | 32,835 |
| Socket calls | 17,416 | 13,540 |
| Calls carrying frames for multiple streams | 5,906 | 3,973 |
| Calls using `writev` | 7,977 | 7 |
| Calls using `send` | 9,439 | 13,533 |
| Partial writes, continuations or `WouldBlock` | 0 | 0 |
| RPCs with a single 4,140-byte DATA payload | 7,977 | 7 |
| Initial headers and first DATA in separate calls | 8,174 | 8,192 |
| Last DATA and trailers in separate calls | 7,983 | 5,634 |
| Handlers reaching `select!` without budget | 507 | 0 |

A single call can finish one RPC and start several others. We count each
socket call once, then check the two boundaries per stream separately.
All 507 handlers reaching `select!` without budget already had request
DATA and started in a later connection poll. The last charge was a write
for 231, EOF for 124, a read for 92 and a message batch for 60. Callbacks
can coalesce, so a wake count alone cannot measure scheduling delay.

## Does a prior split predict delay?

We group each request by the most recent trailer write completed strictly
before the request joined the accept queue. A split means that the previous
response's last DATA frame finished in a different call from the start of
its trailers. A mixed write finished trailers of both kinds. None means no
prior completed trailers. Group membership uses only observations available
when the request arrived.

Pooled p99 in µs on the **instrumented** server. Pending runs from queue
entry to dequeue. Before accept and in `poll_closed` count only time
overlapping that wait. First poll to headers ends when the server submits
the initial metadata. Percentiles can select different RPCs.

| Slots | Previous trailers | RPCs | Pending | Before accept | In poll_closed | First poll to headers | No budget |
|---|---|---:|---:|---:|---:|---:|---:|
| 8 | all | 8192 | 278.78 | 249.89 | 61.56 | 585.14 | 507 |
| 8 | split | 7958 | 278.78 | 249.21 | 61.56 | 578.47 | 496 |
| 8 | joined | 124 | 212.25 | 181.22 | 45.41 | 130.88 | 1 |
| 8 | mixed | 93 | 264.68 | 251.81 | 53.62 | 739.54 | 10 |
| 8 | none | 17 | 404.65 | 385.26 | 73.51 | 75.17 | 0 |
| 1 | all | 8192 | 214.18 | 201.29 | 34.91 | 31.91 | 0 |
| 1 | split | 840 | 155.36 | 143.30 | 31.52 | 26.69 | 0 |
| 1 | joined | 4469 | 223.32 | 206.29 | 40.34 | 31.87 | 0 |
| 1 | mixed | 2858 | 215.98 | 200.89 | 31.30 | 32.09 | 0 |
| 1 | none | 25 | 153.14 | 149.24 | 35.80 | 83.79 | 0 |

At eight slots the split group had higher p99. Its comparator had just 124
requests. At one slot the direction reversed. Several requests can share a
single preceding write. This association cannot establish causality.

## Separate server experiment

The four framed messages total 4,140 bytes. They cross the
[4,096-byte threshold](https://github.com/mingley/pure-protobuf/blob/83af17c6c29a5597b75e1623f5946dbc2ed82c1d/pbrs-grpc/src/h2_backend/codec/framed_write.rs#L75-L85)
for chaining a DATA payload into a vectored write. The trial raises just
the vectored threshold to 8,192 in private server builds. This lets the
buffer copy more DATA before flushing and also raises the minimum space
the encoder requires to accept a frame. Both effects matter.

[Tracing the trial](large.json.xz) confirmed that the change affected
the intended writes. One trial connection also sent a final GOAWAY after
its last trailers. The trace includes those 17 bytes and one extra call.

| Per 8,192 RPCs | 8 slots, stock → trial | 1 slot, stock → trial |
| --- | ---: | ---: |
| Socket calls | 17,416 → 10,181 | 13,540 → 14,230 |
| Separate final DATA and trailer writes | 7,983 → 1,810 | 5,634 → 5,504 |
| Handlers without budget | 507 → 330 | 0 → 0 |
| Waited across a poll ending with spare budget | 499 → 323 | 0 → 0 |

### What the client observed without tracing

Only the server changed. The [64 fresh starts](paired.json.gz) kept the same
compiled client and completed 640,000 RPCs without errors. Each cell reports
the median of four **paired ratios**. Latency uses stock / trial, throughput
uses trial / stock. Above 1 favors the larger threshold.

| Queue and connections | First p99 | Completion p99 | Successful RPC/s | Same binary completion p99 range |
| --- | ---: | ---: | ---: | ---: |
| 8 slots, one connection | 0.901× | 0.905× | 0.807× | 0.788–1.770× |
| 1 slot, one connection | 0.693× | 0.750× | 0.889× | 0.780–1.185× |
| 8 slots, two connections | 0.893× | 0.906× | 1.041× | 0.926–1.682× |
| Unary | — | 0.912× | 0.929× | 0.672–1.226× |

Eight-slot throughput lost three of four pairs. One-slot completion p99
lost all four. The two-connection throughput result came with worse tails.
Each four-start block included two runs of the same stock binary as a noise
control and one stock / trial pair. Start order rotated across blocks.
A [separate stock-only control](aa.json.gz) completed 320,000 RPCs and
also showed large variation. These local results do not establish a slowdown
of a particular size. They give no basis to ship the trial.

The [mixed-load smoke test](mixed.json.gz) completed all 74 small calls
during bulk traffic and admitted the post-drain probe on each build.
Use the archived binary hashes to match these results to the paired run.
The embedded source stamp describes the working directory at launch.
Compilation was active during this smoke test, so use it only for progress.

## Where to look next

Of the 507 delayed stock handlers, only eight resumed on the very next
connection poll. For 499, at least one intervening poll finished with
unused budget. For 424, another handler reached `select!` with budget in
an intervening poll. The trial showed the same pattern for 323 and 292
of 330 delayed handlers respectively. Each delayed handler was polled
exactly twice before submitting headers. Count a handler once even if
several intervening polls qualify.

Trace the delayed RPC's own wake, ready-queue insertion and next poll.
Distinguish late wake delivery from waiting after becoming runnable. A
connection poll has no obligation to repoll a child that has yet to wake.
Preserve early metadata, cancellation, deadlines, stream backpressure,
terminal status and mixed-load fairness.

## Replay

Local dev-loop, December 16, 2026. Linux x86-64, AMD EPYC 9V74, shared CPUs
0–3, two Tokio 1.53.1 workers per process. Plaintext loopback, Prost 0.14.4,
eight closed-loop requests in flight, zero-filled payloads and length checks.
All four archives recorded zero CPU throttles. The capture uses 2,048 calls
per launch and untraced tests use 10,000. No Tonic comparison, TLS, CPU cost,
allocation count, matched offered load or independent host was measured here.

```sh
d=docs/evidence/rx-10k
python3 -B "$d/test_writes.py"
python3 -B "$d/report.py"
python3 -B "$d/report.py" "$d/large.json.xz"
python3 -B "$d/control.py" "$d/aa.json.gz"
python3 -B docs/evidence/rx-10j/compare.py "$d/paired.json.gz"
# Linux only, exercises partial writes and errors on a local socket pair
python3 -B "$d/verify.py"
# Fresh local builds and captures with cached dependencies and protoc 35.1
CPUS=0-3 bash "$d/replay.sh"
```

[Preparation](prepare.py) instruments private copies of the pinned server
and Tokio. The [observer](socket.c) attaches only to the single loopback
load server. It records timestamps, thread IDs, write results and HTTP/2
frame metadata. [Replay](report.py) matches each grant to a syscall by
order, thread and poll interval. It reconstructs every accepted byte from
frame lengths including nine-byte headers, verifies all stream IDs and
4,140 bytes of DATA per RPC, then reconciles each poll's budget.
[Smoke checks](smoke.c) exercise split headers and payloads, short writes,
`EAGAIN` and `EPIPE`. Timing comparisons use separate uninstrumented builds.
