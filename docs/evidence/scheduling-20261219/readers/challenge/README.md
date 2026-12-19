# Waiting for a competing request before giving up a stream slot

[Patch](trial.patch) · [All cases](peer/cases.md) · [Individual runs](peer/calls.csv) · [Queue allocations](allocations.csv)

**Keep the patch disabled.** The same request still lost 32 consecutive
openings, even with a poll on every cycle. A different order of three
runnable tasks was enough to reproduce it.

## What changed

In the [previous trial](../probes/), when the only waiter had been
notified, a driver poll could immediately remove its priority. This
trial protects the last slot while other slots remain available to any
caller. After the last notification the driver can park. A new caller
queues and wakes it to resume the search. Driver polls alone no longer
revoke a lone waiter's preference.

The driver widens its search through 1, 4, 16, 64 and 256 entries,
then wakes all remaining waiters. No ID is assigned to a task that
might never run. Migration replaces the registered driver wakeup.
Cancellation, stream exhaustion, resets and SETTINGS changes are
covered by the tests.

The original test now gives the opening to A when the order is
driver, B, A. In the [new schedule](overtake.patch), B challenges,
the driver notifies B, then B opens before A polls. A sees a full
connection. Repeat 32 times. When B stops, A gets ID 67. The driver
can bound how long it delays waking B. It cannot bound how often
A loses after the wake. Reserving a slot unconditionally for A could
strand B indefinitely if A stops polling.

A next experiment could let the driver submit a bounded queue of
already eligible requests. Measure queued body and header retention,
cancellation before stream assignment and progress when the oldest
request cannot run. The [h2 pending-open queue](https://docs.rs/crate/h2/0.4.19/source/src/proto/streams/prioritize.rs)
operates later, after the caller has obtained an ID.

## Fixed Tonic server

Six blocks rotate all three client orders against the unchanged Tonic
0.14.6 server. All use Prost 0.14.4 on one connection with 256 stream
slots. Calls get two 64-byte replies, normally 10 ms apart. Each
measurement lasts two seconds after three warm-ups. Server CPUs 0–1,
client CPUs 2–3, two Tokio workers per endpoint on a shared AMD EPYC
9V74. Throughput is the median paired ratio to the baseline. The
remaining times are medians of first-reply p99 in ms.

| In flight | Throughput | Before | Trial | Tonic | Wins vs before | Wins vs Tonic |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 1.006× | 1.837 | 1.329 | 2.388 | 3/6 | 5/6 |
| 512 | 0.991× | 66.322 | 41.943 | 28.115 | 6/6 | 1/6 |
| 1,024 | 0.992× | 172.201 | 97.956 | 59.784 | 6/6 | 0/6 |
| 512, no pause | 0.906× | 23.409 | 25.703 | 18.732 | 1/6 | 0/6 |

With a pause and 1,024 calls, median first reply fell from 25.147 to
1.754 ms. Client CPU fell from 30.10 to 21.67 µs per success, against
27.57 for Tonic. Each improved in all six blocks against both peers.
First-reply and completion p99 lost every block against Tonic. Without
the pause the trial lost five throughput comparisons against the baseline.

The table below counts admission rejections over six two-second windows.
Every intended offer reached admission. Every admitted call succeeded.
No scheduled run passed the completion and dispatch lag requirements,
so no comparison of latency at these rates qualifies.

| Offers/s | Scheduled per client | Before rejected | Trial rejected | Tonic rejected |
| ---: | ---: | ---: | ---: | ---: |
| 6,500 | 78,006 | 237 | 0 | 0 |
| 17,000 | 204,000 | 62 | 24 | 2,536 |
| 25,000 | 300,000 | 47,924 | 49,792 | 64,911 |

In the [isolated queue test](../ordered/memory.py), registering 1,024
waiters requested 81,864 bytes vs 32,776 before, ten allocations in each
case. One waiter cost 264 bytes vs 136. Tokens stayed at 24 bytes. Repoll,
cancellation and warm refill required no allocations. A full drain requested
49,056 bytes in both. The CSV labels the trial `reuse`. This test measures
requested storage, excluding the transport and allocator overhead.

## Verification and replay

The [first 1,120 library tests](tests.log.gz) ran at the measured source.
Two [test-only additions](stalls.patch) cover a migrated driver with a
stalled writer and reentrant waker drop ([1,122 tests](stalls.log.gz)).
The [last run](overtake.log.gz) passed 1,123 including the counterexample.
Only the first patch was used for timings.

From the repository root run
`bash docs/evidence/scheduling-20261219/readers/ordered/replay.sh challenge`.
The [two release builds](peer/binaries.sha256) use
[6d02173e](https://github.com/mingley/pure-protobuf/commit/6d02173e8429da98837f8d8410b2c161e6b2b9ea)
with Rust 1.100.0 and the locked dependencies. The server and Tonic client
use the baseline binary. Run `python3 -B docs/evidence/scheduling-20261219/readers/verify.py`
to check the [summaries](peer/reports.jsonl.gz), queue costs and tests.
The [exploratory profiles](profiles.json.gz) include uninstrumented and
profiled baseline JSON, gperftools counts and folded stacks at 500 Hz.
They are excluded from every score.
