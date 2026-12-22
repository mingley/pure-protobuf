# A response waker can reenter the HTTP/2 engine

[Regression](regression.patch) · [Failure](red.txt) · [Response-only trial](response.patch) · [Checks](checks.txt) · [Replay](replay.sh)

Cloning a `Waker` can run caller code. The [registration helper](../../../../../pbrs-grpc/src/h2_backend/proto/streams/counts.rs)
already defers dropping displaced wakers. It still clones the replacement
during the locked transition. A clone callback that acquires the same
mutex can deadlock. This also matters to [cancellation after admission](../submission/).

The test reuses the admission test's static waker table. It probes both
locks without blocking, and supplies final HEADERS during the clone only
when both are free. On f44e0001 plus the regression, the response test
reported a held stream mutex. The ready response and admission controls
passed. This demonstrates a reachable lock conflict without hanging a
test or requiring a stalled peer.

The trial releases the mutex, clones the new waker and resolves the live
stream again. It checks for a response or reset before storing anything.
A ready response needs no clone. Polling an already registered task
needs no replacement. A newly pending task or a migration acquires the
mutex twice. The old task and unused replacements drop after unlocking.

The [four focused tests](checks.txt) passed with the trial, including
a registration replacement followed by an equivalent poll. All 1,118
gRPC library tests passed. Neither suite measures the latency impact.

**This prototype remains disabled.** The [follow-up](../../../registration-20261220/)
also detaches the stale reader before invoking either callback.

The extra lock acquisition needs a
fixed-peer latency and CPU comparison. Informational headers, push,
DATA, trailers, send and drain waits and driver registration still use
the shared helper. Each needs its own check for an event arriving during
registration. The response and submission patches are independent
experiments, tested separately.

```sh
bash docs/evidence/scheduling-20261219/readers/registration/replay.sh "$(mktemp -d)/source"
```
