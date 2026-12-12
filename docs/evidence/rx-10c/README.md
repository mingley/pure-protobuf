# When does a server yield find another reply?

**With a one-slot queue, both yields picked up more input.** With the default
eight slots, the server waited once for the producer and never yielded during
a burst. The initial queue wait is the next place to profile for that case.

[Run the check](#run-the-check) · [Saved paths](results.json) ·
[Earlier wake counts](../rx-10b/README.md) · [Performance gaps](../../gap-audit.md#endpoint-performance)

## What made the server wait?

The native server sent four 1 KiB replies over plaintext loopback TCP to
a generated native or Tonic client. Each row covers 128 measured calls per
run, split evenly across clients, one or four active calls, and original or
forwarding wakers. Every call in a given row had the same sequence.

| Producer and queue | Server waits in order | Replies found immediately after yielding | Native client body waits |
| --- | --- | --- | ---: |
| Burst, 8 slots | Queue | No yield | 0 |
| Burst, 1 slot | Queue → yield → queue → yield | 2 of 2 yields found more input | 2 |
| 10 ms between replies, 8 slots | Queue → yield → queue → queue → queue | 0 of 1 yields found more input | 4 |

**Queue** means the response channel returned `Pending` while the server also
watched for a reset. Tokio can return `Pending` when its cooperative budget
runs out. A **yield** gives the producer a scheduling turn. We checked the
very next nonblocking receive in the [server drain](../../../pbrs-grpc/src/server/drain.rs#L1136)
to find out whether the turn helped refill the batch. All observed native
client body waits occurred on HTTP/2 DATA. The probe leaves the internals
of the Tonic client and both clients' initial request phases unclassified.

### Why a wake count alone is insufficient

None of those three workloads stalled at the native server's HTTP/2 capacity
poll. For a positive control we changed only the native pair's flow settings.
We reduced the server send buffer from 400 KiB to 512 bytes and requested
1 KiB stream and connection windows at the client. The control produced
**128 capacity waits across 16 serial calls** and **135 across 16 calls in
groups of four**. Actual peak overlap reached four on the same connection.

The serial control had 144 pending service polls including the initial 16
queue waits, but the forwarding waker received only 32 callbacks. The
concurrent control had 151 pending polls and 26 callbacks. These count
different events. The trace identifies where a poll stopped. It cannot tell
which event caused the executor to poll again or how long the wait lasted.

## Run the check

From the repository root, replay the saved counts with Python 3.

```sh
python3 -B docs/evidence/rx-10c/report.py
```

For a live run, use Bash, Git, tar, the repository Rust toolchain and
`protoc`. The [script](run.sh) exports the exact source from local Git history
to a temporary directory, applies the [probe](sites.patch) there, runs the
loopback test and removes the export. No existing checkout files change.
The [pinned commit](https://github.com/mingley/pure-protobuf/commit/72886fb554a25b10cbd0092bded240b86308da77)
must be present locally. Cargo can use its normal dependency cache.

```sh
bash docs/evidence/rx-10c/run.sh
```

Each line totals 16 measured calls after eight sequential warmups. `N` is
the requested group size. `peak` is the observed number of overlapping
service futures. `wake` counts server callbacks in the forwarding run.
A dash means there was no observer for that count.

- `Q` counts queue waits. `Y+` and `Y0` separate yields followed by a successful
  refill from those followed by an empty receive.
- `cap` and `rec` count waits for HTTP/2 send capacity and buffer reclamation.
  `unk` and `mix` preserve unclassified and conflicting server waits.
- `start` and `body` count pending client polls through response headers and
  through final status respectively. `data` counts the native DATA subset.
  The JSON preserves every distinct per-call sequence and its frequency.

## Evidence and next experiment

RX-10c, December 12, 2026. The test ran on Linux 6.18.64 x86-64 with Rust
1.100.0, protoc 35.1, Tokio 1.53.1, Prost 0.14.4 and Tonic 0.14.6. Three
fresh processes each passed 28 cells and produced identical JSON. The
archive stores one copy with SHA-256 `147cf99a41f184765141491a30c6b1c5ce38954a48fde55188885d34b94d8b32`.
Original and forwarding wakers produced the same wait paths. The 12 serial
cells with ordinary windows matched RX-10b's pending polls and callbacks.

The [markers](waits.rs) are scoped to one synchronous poll. Each invocation
[records its own path](traces.rs) and reconciles it against its outer pending
poll count. Warmups finish before measured groups begin. Both peers check
the seed-7 noise payloads. Each call must deliver four replies and end
successfully. The server connection must shut down before runtime teardown.

This is a single-thread diagnostic without a load generator. There is no
Tonic server comparison or CPU, allocation, latency or throughput estimate.
For the default burst, measure the initial producer handoff on separate
client and server cores under matched load. Keep both implementations'
producer tasks, validation, queue depth and payloads equal. Retain the
one-slot and paced cases as controls for any batching change.
