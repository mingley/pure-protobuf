# Waking older requests first

[Disabled patch](trial.patch) · [Fixed server](peer/cases.md) · [Memory](allocations.csv) · [Tests](tests.log.gz)

The [admission trace](../overtakes/) showed many later requests
taking stream IDs ahead of earlier waiters. This trial adds a linked
list of live registrations inside the slab. On a successful response
close through HEADERS, it wakes the oldest waiter for each slot that
opens. Only selected callers get first access during that driver poll.
No stream ID or capacity is reserved. On the next driver poll the
preference ends. If capacity remains, the driver notifies everyone.
The driver explicitly wakes itself so progress does not require more
peer traffic. SETTINGS changes, resets and terminal errors retain
the full broadcast.

All 1,117 default library tests passed, including 47 admission tests.
One wire test parks a selected caller and leaves it unpolled or drops
it. A second test covers cancellations, waker replacement, new callers,
exhaustion of stream IDs and EOF. This is an experiment. The production
client retains the indexed broadcast queue.

## Measured trade-offs

Against the unmodified client at 9561e101, the ordered client
improved first-reply and completion p99 at 512 callers in every block.
It lost throughput and both p50s in every block. At 1,024 callers
it used less CPU in five blocks, but lost both p99s in all six. Tonic
had lower tails in every paused run at 512 and 1,024. Removing the
pause helped the trial. It won four blocks on throughput against
9561e101 at a paired median of 1.139× and five on first-reply p99.

| Calls in flight | RPC/s vs 9561e101 | Previous first p99 (ms) | Ordered first p99 (ms) | Tonic first p99 (ms) |
| --- | ---: | ---: | ---: | ---: |
| 128 | 1.001× | 2.897 | 1.860 | 2.244 |
| 512 | 0.974× | 65.341 | 54.841 | 20.110 |
| 1,024 | 0.987× | 181.035 | 201.137 | 47.981 |
| 512, no pause | 1.139× | 26.964 | 20.720 | 23.220 |

At 17,000 offers/s the driver rejected no offers for the trial vs
563 before. At 25,000 it rejected 51,021 vs 47,443. All 54 scheduled
runs missed the completion or dispatch lag requirement. No scheduled
latency comparison qualifies. This trial leaves the order of later
retries to the executor. The [next experiment](../probes/) keeps each
waiter's age and expands the set of tasks notified before falling back
to a full wakeup. Repeated overtakes remain possible.

## Cost of maintaining order

The two links per slot and queue endpoints cost memory. The
[allocator harness](memory.py) measures registration and full drains
in isolation. It counts requested bytes, including growth, on x86-64.
The allocation file uses `before` for 9561e101 and `reuse` for the
trial to match the [original harness](../../admission-queue/indexed/memory.py).

| Empty queue to | Previous bytes | Trial bytes | Allocation calls, both |
| --- | ---: | ---: | ---: |
| 1 waiter | 136 | 296 | 2 |
| 1,024 waiters | 32,776 | 98,216 | 10 |

Repoll, cancellation, refill and insertion into the warm queue took no
new allocations. Tokens stayed at 24 bytes. A full drain with 1,024
waiters requested 49,056 bytes in either version. The harness excludes
partial wakes, task storage, allocator overhead and retained heap size.

## Replay

From the root, run `bash docs/evidence/scheduling-20261219/readers/ordered/replay.sh`.
Both arms use 9561e101. Only the experimental client gets the patch.
The fixed Tonic 0.14.6 server and Tonic client come from the unmodified
binary. The counts and [raw load reports](peer/reports.jsonl.gz) form a
separate six-block experiment. Compare against the matched
controls in this run. No probe instrumentation was compiled in.
