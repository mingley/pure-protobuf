# Task polls during four-reply streams

**RX-10g · December 16, 2026.** The pbrs server ran fewer instructions
and polled fewer tasks per call. The same native client polled more
tasks when connected to that server. The [first reply still arrived
later at p99](../grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear)
in separate timing runs. Counts alone cannot explain the delay.

## Work per successful RPC

Medians of four paired instruction profiles. The pbrs client, Prost 0.14.4,
one plaintext connection, two Tokio workers per process, eight calls in
flight and four 1 KiB replies stayed fixed. Only the server changed.
The server queue has eight slots. These are process totals after subtracting
a smaller run, including work outside async tasks.

| Where measured | Server | Instructions | Async task polls | Tokio task wakes |
| --- | --- | ---: | ---: | ---: |
| Server | pbrs-grpc | 39,116 | 1.14 | 0.14 |
| Server | Tonic 0.14.6 | 60,756 | 3.80 | 2.97 |
| Client | pbrs-grpc | 38,220 | 5.67 | 6.19 |
| Client | Tonic 0.14.6 | 36,677 | 4.46 | 4.69 |

Both servers polled each spawned producer once. The pbrs producer used
5,114 instructions per call and Tonic used 3,218. Tonic spent another
31,551 in its per-stream tasks. The native connection handles several
streams in one poll, so the connection and stream costs belong together.
On the client, HTTP/2 connection polls rose from 1.23 with the Tonic server
to 1.74 with the pbrs server. Compare [header and DATA timing](../rx-10f/README.md)
before deciding whether a different write policy could help.

## Counting and replay

The [capture](scheduler.json.gz) retains each side's instruction total,
task and wake call edges, raw profile digest, workload and completion
metrics from [the pinned binary](../grpc-endpoints-20261216/README.md#reproduce).
[The reader](scheduler.py) validates full self-instruction sums at capture.
It charges inclusive instructions to Tokio async task polls only at
dispatch from a worker. The enclosing blocking task would double count
those polls. Other costs stay in the remainder. Wakes count calls to Tokio's
`wake_by_val` and `wake_by_ref`, including calls that may coalesce.
They do not count all OS wakeups, context switches or cross-thread handoffs.

Each block runs both servers at 32 and 256 completions, balancing both
server orders and both count orders. Divide the difference in counts by
224 before taking the median. Individual medians need not sum. Instrumenting
both processes can change scheduling. Keep latency, throughput and OS CPU
claims separate. The [single-stream SX test](../sx-client-stream/README.md)
has different producer and polling behavior.

Run at the repository root with Python 3.12. For a fresh capture use
Valgrind 3.24 on Linux with the plain timing build from [SB-27r](../grpc-endpoints-20261216/README.md#reproduce)
at `a1ee165`. Run the last command before removing that checkout.

```sh
dir=docs/evidence/rx-10g
python3 -B "$dir/scheduler.py"
python3 -B "$dir/test_scheduler.py"
taskset -c 0-3 python3 -B "$dir/scheduler.py" \
    --source "$out/src" --build "$out/clock" --data "$out/scheduler.json.gz"
```
