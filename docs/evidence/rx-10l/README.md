# Where a streaming handler waits for its next poll

In 396 of 422 delayed calls, the connection finished another poll with
budget to spare **before Tokio delivered the handler's wake**. No complete
connection poll intervened after the handler joined the ready queue.
Changing the order of ready handlers would miss this part of the delay.

[Source · 0196d06](https://github.com/mingley/pure-protobuf/commit/0196d06463d1758445f9183fd6505edc5edfe708) ·
[Server results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Previous socket trace](../rx-10k/README.md) · [Replay](#replay)

## Following the same RPC

Each [traced configuration](wakes.json.xz) ran four fresh HTTP/2 connections
in sequence, 2,048 RPCs apiece. The native client kept eight calls in flight.
Each request carried 1 KiB and received four 1 KiB replies. Only the capacity
of the server response channel changed. At eight slots, 422 of 8,192 calls
reached the handler's first `select!` with no cooperative budget. At one slot,
none did.

All 422 delayed calls had an individually matched Tokio registration,
dispatch, child callback, insertion, dequeue and next service poll. Each
row below pools the same calls. Percentiles can select different calls.

| Server interval in µs | Median | p99 |
| --- | ---: | ---: |
| End of depleted service poll to next service poll | 103.773 | 3,569.569 |
| End of depleted poll to Tokio dispatch | 92.637 | 3,538.793 |
| Dispatch to start of queue insertion | 0.070 | 0.250 |
| Start of insertion to dequeue | 8.954 | 42.527 |
| Dequeue to next service poll | 0.031 | 0.150 |

The wait for dispatch accounted for at least half the gap on 402 calls.
Only 121 dispatches invoked the connection's notification callback, 55
while polling and 66 while idle. A child can enqueue after another wake has
taken the parent's `AtomicWaker`. Counting parent callbacks would miss 301
child wakes. No tagged child lost the queue insertion race in these runs.

## How much did the observer change?

The [short runs](wakes.json.xz) rotate three unmodified launches and
one instrumented launch through all four positions. Every launch uses
the same unmodified client. Medians across four blocks, client p99 in µs.

| Slots | Server | First reply | Completion | RPC/s |
| ---: | --- | ---: | ---: | ---: |
| 8 | Stock A | 706 | 734 | 35,282 |
| 8 | Stock A repeat | 776 | 829 | 39,390 |
| 8 | Stock B | 743 | 768 | 34,279 |
| 8 | Traced | 1,168 | 1,229 | 35,119 |
| 1 | Stock A | 546 | 715 | 27,846 |
| 1 | Stock A repeat | 610 | 830 | 23,959 |
| 1 | Stock B | 760 | 943 | 25,099 |
| 1 | Traced | 544 | 682 | 25,883 |

The traced eight-slot tail is higher than any stock median. Use event
order to guide the next test. The absolute gap cannot predict an
untraced speedup. The independent [stock repeats](aa.json.gz) ran
320,000 more calls, with eight 10,000-call launches per case.

| Untraced medians | First reply p99 µs | Completion p99 µs | RPC/s |
| --- | ---: | ---: | ---: |
| 8 slots | 740 | 779 | 37,022 |
| 1 slot | 514 | 620 | 28,805 |
| Two connections | 335 | 348 | 85,367 |
| Unary | — | 258 | 83,451 |

All 385,536 calls completed. No cgroup throttling was observed. Even
the identical eight-slot builds ranged from 0.82× to 1.28× throughput
in paired launches. These are closed-loop diagnostics on one host.
The [mixed-load smoke](fair.json) completed 843 bulk and 74 small calls
and the post-drain probe. Its working directory had documentation edits.
At this revision the smoke writer reported stale crate versions. Use the
[pinned lock](https://github.com/mingley/pure-protobuf/blob/0196d06463d1758445f9183fd6505edc5edfe708/rpc-bench/Cargo.lock)
for pbrs 0.2.4, pbrs-grpc 0.1.3 and Tonic 0.14.6. Only native ran here.

## Replay

From the repository root with Python 3.11 or later, run the first two
commands offline. The third rebuilds and captures on Linux with Rust 1.100.0,
protoc 35.1 and cached dependencies. This run used logical CPUs 0–3 on an
AMD EPYC 9V74, a four-CPU quota and two Tokio workers per process.

```sh
d=docs/evidence/rx-10l
python3 -B "$d/report.py"
python3 -B "$d/test_wakes.py"
CPUS=0-3 bash "$d/replay.sh"
```

[Preparation](prepare.py) stages private copies of Tokio 1.53.1 and
futures-util 0.3.34. [Registration](deferred.py) verifies the child
waker against the service poll and tags its slot in Tokio's defer queue.
[Delivery](ready.py) checks the same task allocation in the callback.
Only a winning insertion carries its ID through dequeue. A concurrent
consumer may resume before notification returns. [Analysis](report.py)
checks the handler counts against the connection polls and leaves duplicate
wakes out of queue times. No production dependency or wake policy changed.

The next experiment should keep a depleted handler eligible for a later
connection poll with fresh budget. Check progress under cancellation,
deadlines and backpressure and avoid spinning on a depleted task. Require
untraced controls at both depths, unary and two connections before testing
matched load and separate Tonic endpoints.
