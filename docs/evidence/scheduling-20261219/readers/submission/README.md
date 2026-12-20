# Submitting complete requests in FIFO order

[First patch](trial.patch) · [Deferred resets](driver.patch) · [Test results](tests.txt) · [Replay](replay.sh)

**Keep both patches disabled.** The earlier [wake-only experiment](../challenge/)
let 32 younger requests pass a caller waiting for the only peer slot.
In the new wire test, a private HTTP/2 driver sends complete requests.
The oldest gets ID 3 and the 32 followers get IDs 5 through 67, even
though the first caller waits to poll its ticket until every follower
has reached the peer. No native RPC uses this path. There are no new
latency or throughput measurements.

## What the ordering guarantee costs

The experiment consumes the connection's only sender. Submitting hands
over an immutable standard POST and a complete uncompressed gRPC frame.
It can send before the first ticket poll. The driver holds one capacity
registration for the queue head, assigns IDs in insertion order and
queues DATA with END_STREAM without awaiting the caller. HTTP/2 still
controls transmission through both flow windows.

For a connection limit `N` from 1 to 1,024, the experiment enforces
three independent bounds.

| Resource | Limit |
| --- | --- |
| Request copies | Up to `N` permits. Each covers a frame of at most 4,096 bytes including its prefix, also capped by the configured stream buffer. The authority copy and static path are each limited to 1,024 bytes. |
| Active streams plus pending opens | Each new opening requires room under both `N` and the current peer limit. A canceled pending open can still owe HEADERS and RST_STREAM after its DATA is discarded. |
| Submission driver work | At most 16 steps per poll, including resets and empty notifications. A canceled follower can require a scan of the bounded queue. |

Both the DATA owner and the unobserved result retain the permit. The
4 MiB maximum for the driver's frame copies excludes header storage, response
buffers, task registrations and allocator overhead. Admission can
reject a new submission when permits run out.

A ticket drop or an RPC cancel signal can stop the driver before it
claims an ID under the stream lock. The observer holds no cancellation
sender. After a claim, cancellation or driver shutdown can leave the
request's remote outcome unknown. Upload errors preserve both stream
handles for the caller.

## Why a second patch was needed

In the first patch, canceling a published result could reset a stream
inside the cancellation callback. A custom waker clone can invoke that
callback during registration with the same engine lock held. The
second patch keeps unclaimed results with the submission driver.
Cancellation moves the matching result to its reset queue. The driver
drains resets even while the next request waits for peer capacity.
It checks the ticket's identity on every slot retrieval.

The registration test uses a parked driver with a no-op waker. A custom
waker that immediately polls the driver from the cancellation notification
could still reenter the engine. The executor must schedule both drivers
outside protocol locks.

Progress requires peer capacity and flow credit. A caller that leaves
a large response unread can pin receive credit. FIFO admission supplies
no wall-clock bound.

## Verification

| Applied to `353b28fc` | New tests | `owned_` filter | Full gRPC library |
| --- | ---: | ---: | ---: |
| First patch | 13 | 19 passed | 1,128 passed |
| Both patches | 17 | 23 passed | 1,132 passed |

The filter also selects six existing tests. The wire checks cover
reverse polling, migration, cancellation without peer traffic, zero
upload credit, GOAWAY and EOF. A paused writer with no peer limit
survives 100 cancel and refill cycles at local limit one. It then
emits HEADERS and reset on ID 1, followed by the next request on ID 3.
The additional tests exercise cancellation during publication and
under the engine lock, receipt slot reuse and driver teardown.

The replay applies the patches in order to an archived checkout and runs
the tests serially. Run it from the repository root with a fresh path.

```sh
bash docs/evidence/scheduling-20261219/readers/submission/replay.sh "$(mktemp -d)/source"
```

A native path still needs to account for deadlines, metadata, upload
budgets, logging and retry semantics.
Measure allocation cost, the no-pause control and fixed-peer tail
latencies with identical flow and framing limits.
