# What ran before the server woke a deferred handler?

**The connection kept serving new requests while the handler waited.**
In both [RX-10t captures](../../rx-10t/reader/README.md), a median of
27 other requests entered the server's HTTP/2 queue and submitted response
headers before Tokio dispatched the waiting handler's wake. All 121 selected
handlers saw a later connection poll on their original thread finish with
budget left before dispatch.

These are the server-side delays from [RX-10t](../../rx-10t/reader/README.md),
separate from the client read-to-decode delays. Of 121 selected calls,
113 spent over half their first-reply latency between the first service poll
and header submission. In **109 of 121**, complete intervening connection
polls on the original thread alone accounted for over half. In **zero** did
the interval from wake dispatch to the next service poll exceed half.

## How long was the wait?

All times are median wall µs. Dispatch wait runs from the end of the
depleted service poll to the tagged wake. Same-thread polls are a subset
of that wait. Resume runs from wake dispatch to the next service poll.
The last column counts calls in which same-thread polls took over half
of the entire client first-reply latency.

| Capture | Selected | First reply | Dispatch wait | Same-thread polls | Resume | Over half |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [RX-10t](t-results.gz) | 73 | 1,147.34 | 945.55 | 926.76 | 13.67 | 69 |
| [RX-10t repeat](t-repeat.gz) | 48 | 1,181.34 | 838.67 | 770.99 | 15.97 | 40 |
| [RX-10q](q-results.gz) | 43 | 1,654.70 | 1,182.92 | 993.37 | 17.59 | 33 |
| [RX-10q repeat](q-repeat.gz) | 81 | 1,530.51 | 1,226.57 | 1,119.30 | 13.57 | 72 |

Even **after** the first intervening same-thread poll finished with
spare budget, a median of 646.09 and 302.00 µs remained until dispatch
in the two RX-10t captures. In 101 of the 121 intervals another request
arrived and submitted headers after that point and before dispatch.
The [earlier captures without the client socket probe](../../rx-10q/README.md)
had at least one such spare poll in 117 of 124 selected calls.

## Which calls?

These runs used [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
with a fixed Prost client, one connection, eight concurrent RPCs, four
1 KiB replies and two Tokio workers per endpoint. RX-10t observed 681
and 587 depleted handler checks among 12,288 traced native calls per
capture. RX-10q saw 629 and 641 at eight response slots and **zero**
with one slot across 24,576 traced native calls.

Take each launch's 21 slowest first replies of 2,048, exclude its
first eight stream IDs and keep native eight-slot calls deferred at the
[handler](../../../../pbrs-grpc/src/server/drain.rs) budget check.
The Tonic, untraced and identical repeat launches stay in the source
controls. They lack matching handler wake events. These selected waits
cannot establish a throughput gain or predict p99 at matched rates.

## Next experiment

Changing the order of already-ready children cannot directly address the
observed pre-dispatch delay. In the pinned Tokio 1.53.1 source,
`src/macros/select.rs` checks cooperative budget before branch polling.
[The observer](../../rx-10l/deferred.py) follows that exact deferred
child to wake dispatch. In `src/runtime/scheduler/multi_thread/worker.rs`,
`maintenance` periodically calls `park_yield`, which reaches
`defer.wake()`. A worker can also dispatch deferred wakes when it runs
out of runnable work. The trace cannot identify which path triggered
each dispatch or separate CPU time from preemption.

Test a smaller server-only Tokio `event_interval` against the default
61 in an isolated driver. Keep the client fixed, repeat unchanged builds
and try the same runtime setting on both servers. Measure dispatch,
worker CPU, writes, first and final p99, cancellation and throughput
with both queue depths and paced production. Keep the production policy
until uninstrumented runs qualify under the same lag and error budgets.

## Offline replay

Run at the repository root with Python 3.11 or later.

```bash
d=docs/evidence/rx-10u/deferred
python3 -B "$d/test_deferred.py"
python3 -B "$d/deferred.py"
```

Each gzip file references the SHA-256 of the original compact capture.
The [exporter](deferred.py) checks all raw joins through the original
validator and compares each launch to its compact record. It saves block,
depth, stream ID, poll ranges and sibling events in selection order.
Poll records give start, end, [thread ID](../../rx-10k/prepare.py)
and [remaining budget](../../rx-10j/counters.rs). The first poll owns
the depleted check and is excluded from the intervening sum. Count
only complete later polls ending by dispatch. Sibling records give
stream ID, queue entry and header submission strictly inside the wait.
Offsets are ns from the selected call's start. Windows can overlap.
Replay validates retained clocks and joins. Only the raw capture can
establish completeness of the intervening events.

For a new capture keep the raw and compact files from [RX-10q](../../rx-10q/README.md#new-capture)
and [RX-10t](../../rx-10t/reader/BUILD.md) in separate directories.
Set `q` and `t` to those output directories and use fresh destinations.

```bash
d=docs/evidence/rx-10u/deferred
out=$(mktemp -d)
for name in results repeat; do
    python3 -B "$d/deferred.py" --export q "$q/$name-raw.gz" "$q/$name.gz" "$out/q-$name.gz"
    python3 -B "$d/deferred.py" --export t "$t/$name-raw.gz" "$t/$name.gz" "$out/t-$name.gz"
done
```
