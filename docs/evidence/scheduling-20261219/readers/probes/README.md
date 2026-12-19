# Can an older request keep its place?

Shared Linux x86-64 host · AMD EPYC 9V74 · Rust 1.100.0 · dev-loop

[Disabled patch](trial.patch) · [Fixed server](peer/cases.md) · [All runs](peer/reports.jsonl.gz) · [Allocations](allocations.csv)

One blocked caller lost **32 consecutive openings** to younger requests
even though it ran on every cycle. Keep this version disabled.
The [last-slot follow-up](../challenge/) changes which driver poll
can release that preference.

## Why it failed

As in the [first experiment](../ordered/), a successful response ending
in HEADERS gives the oldest waiting request first chance at a slot.
This version remembers queue order across retries. If capacity remains,
the driver scans up to 1, 4, 16, 64 and 256 more entries over successive
polls, then wakes everyone still waiting. Stalled entries count against
each scan. New arrivals cannot restart the sequence. SETTINGS changes,
resets and terminal errors still wake all waiters.

The driver assigns no stream ID and reserves no capacity for a task
that might never run. The six polls bound the delay before fallback
while the driver runs. They put no bound on how often one task can lose.

In the [wire test](repeated.patch) the server allows one stream. A waits
while B has the stream. Each final HEADERS wakes A, B and the driver.
The next driver poll sees nobody else to notify and ends A's preference.
B opens a new request. A polls and finds the slot taken again. After
32 repetitions B stops and A gets stream 67. The [test](repeated.log)
passes by reproducing the problem.

[h2 0.4.19](https://docs.rs/crate/h2/0.4.19/source/src/proto/streams/prioritize.rs)
can queue streams already waiting to open. Here the caller waits before
taking an ID. [Breakwater](https://www.usenix.org/conference/osdi20/presentation/cho)
uses server queueing delay to adjust explicit credits. This experiment
only changes which local tasks learn about an available slot. A useful
next test would let the driver start a queued, still-live request on
its caller's behalf, with bounded storage and cancellation before send.

## Measurements

Six blocks compare three clients against the same Tonic 0.14.6 server.
All use Prost 0.14.4 and 256 stream slots on one connection. Each call
gets two 64-byte replies 10 ms apart except in the no-pause case.

The table shows first-reply p99 in ms, the median of six runs.
Throughput compares the trial with the previous client within each
block. The last two columns count first-reply p99 wins.

| In flight | RPC/s vs previous | Previous p99 | Trial p99 | Tonic p99 | Wins vs previous | Wins vs Tonic |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 1.007× | 1.849 | 1.850 | 2.344 | 4/6 | 5/6 |
| 512 | 0.982× | 66.116 | 21.536 | 20.752 | 6/6 | 3/6 |
| 1,024 | 0.973× | 172.471 | 50.983 | 56.107 | 6/6 | 4/6 |
| 512, no pause | 0.763× | 26.405 | 20.904 | 19.365 | 4/6 | 4/6 |

At 512 and 1,024 with the pause, the trial improved first-reply and
completion p99 in all six blocks against the previous client. It lost
both p50 comparisons in every block. At 1,024 it won four of six
p99 comparisons with Tonic and used less client CPU per call than
either peer in all six. Removing the pause cost 23.7% throughput
against the previous client, with zero wins.

At 6,500 offers/s all three completed all 78,006 calls. At 17,000 the
load driver rejected 141 offers for the trial, 727 for the previous
client and 3,367 for Tonic. At 25,000 those counts rose to 49,643,
48,589 and 59,922 out of 300,000. None of the [54 scheduled runs](peer/calls.csv)
completed every call with maximum dispatch lag at most one tenth of
median completion time. No scheduled latency comparison qualifies.

In the [isolated harness](../ordered/memory.py), registering 1,024
waiters in a cold queue requested 81,864 bytes vs 32,776 before, with
ten allocations each. A full drain requested 49,056 bytes in both.
Warm refill, cancellation and repoll needed no new allocation.
Tokens remained 24 bytes. The CSV calls the experiment `reuse`.
These costs exclude network traffic and retained heap size.

## Replay

The [1,119 library tests](tests.log.gz) ran before adding the separate
counterexample. From the repository root, run
`bash docs/evidence/scheduling-20261219/readers/ordered/replay.sh probes`.
This builds af464c0e with and without the patch. The archived control and
both Tonic peers reuse the [9561e101 binary](peer/binaries.sha256).
The kernel, gRPC library and benchmark source match between these two
revisions. The test-only patch stays out of both measured binaries.
