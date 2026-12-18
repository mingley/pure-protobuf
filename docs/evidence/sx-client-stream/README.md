# Does the client do extra work on a single plaintext stream?

**RX-10e · local diagnostic · December 15, 2026 · [Run it](../../../bench/sx/README.md#diagnose-a-single-plaintext-stream) · [Original client matrix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client/README.md)**

**Tonic still led on median throughput.** With one request in flight on a
persistent stream, pbrs completed 22,922 exchanges/s against Tonic's 25,033.
The pbrs client lost the first three pairs and won the last three. Its
median p99 was 240 µs against 172 µs. The original matrix had three losses.
Keep this case open.

The pbrs client executed about **16% fewer user-space instructions** per
reply in separate Callgrind runs. It needed four Tokio task polls per
exchange against Tonic's five. This evidence weakens the hypothesis that
an extra client task poll explains the throughput deficit. It does not
establish why the original timings differed.

## Six timing pairs

All pairs show **pbrs / Tonic**. Each rate counts checked exchanges, with
one request and its response per exchange. Ratio divides pbrs throughput
by Tonic throughput. Each client started with a fresh Tonic 0.14.9 server.
The [timing rows](time.jsonl) cover 1,297,569 replies with no reported
errors. Each headline median is computed across the six observations
for that metric.

| Run | First | Exchanges/s | Ratio | p50 µs | p99 µs | Client CPU µs | Server CPU µs |
|---:|---|---:|---:|---:|---:|---:|---:|
| 1 | pbrs | 23,175 / 25,518 | 0.908× | 30.22 / 30.69 | 203.65 / 179.07 | 18.55 / 18.57 | 19.07 / 17.55 |
| 2 | Tonic | 11,151 / 28,611 | 0.390× | 44.22 / 30.16 | 1053.69 / 91.78 | 41.07 / 16.56 | 35.69 / 15.87 |
| 3 | pbrs | 7,326 / 13,558 | 0.540× | 49.28 / 31.04 | 1305.60 / 683.52 | 60.05 / 33.48 | 53.50 / 32.01 |
| 4 | Tonic | 22,668 / 20,593 | 1.101× | 30.29 / 30.38 | 277.25 / 340.22 | 19.23 / 22.14 | 18.97 / 20.00 |
| 5 | pbrs | 27,960 / 26,741 | 1.046× | 31.63 / 32.80 | 75.39 / 83.65 | 17.09 / 18.25 | 16.81 / 17.50 |
| 6 | Tonic | 27,625 / 24,549 | 1.125× | 31.74 / 32.14 | 80.45 / 165.12 | 16.58 / 19.22 | 16.58 / 18.08 |

The ratio varied from 0.390× to 1.125×. Client and server CPU per
exchange both rose sharply on the slow runs. For example, pbrs client
CPU went from 18.55 µs in run 1 to 60.05 µs in run 3, while the same
server implementation went from 19.07 µs to 53.50 µs. Client order
alone does not account for the pattern.

## Where did the instructions go?

The [profiled windows](profile.jsonl) cover 165,726 replies. Each column
after Replies gives a count **per exchange**. Instruction counts include
work in called functions. The report assigns each root task poll to one
column and puts the remaining instructions in Outside, including reactor,
timer and benchmark work. Rounding can change the sum by one.

| Run | Client | Replies | Instructions | Driver | Upload | Connection | Boxed tasks | Outside | Task polls | wake_by_val | epoll_wait |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | pbrs | 28,320 | 12,217 | 3,139 | 2,708 | 3,675 | — | 2,694 | 4.000 | 4.000 | 2.000 |
| 1 | tonic | 26,369 | 14,485 | 3,454 | — | — | 8,269 | 2,762 | 5.000 | 5.000 | 2.000 |
| 2 | pbrs | 27,611 | 12,220 | 3,139 | 2,708 | 3,678 | — | 2,695 | 4.000 | 4.000 | 2.000 |
| 2 | tonic | 27,386 | 14,486 | 3,454 | — | — | 8,269 | 2,762 | 5.000 | 5.000 | 2.000 |
| 3 | pbrs | 28,217 | 12,220 | 3,139 | 2,708 | 3,678 | — | 2,695 | 4.000 | 4.000 | 2.000 |
| 3 | tonic | 27,823 | 14,486 | 3,454 | — | — | 8,269 | 2,762 | 5.000 | 5.000 | 2.000 |

- **Driver** covers the application task, including the generated client,
  response decoding and verification. **Upload** and **Connection** cover
  the native [request pump](../../../pbrs-grpc/src/client/streaming.rs)
  and [connection driver](../../../pbrs-grpc/src/client/pool.rs). The
  Tonic stack erases those task types behind boxed futures. Compare
  whole-client totals, since the groups have different boundaries.
- **Task polls** count entries into Tokio's `task::raw::poll`.
  **wake_by_val** counts only calls to Tokio's task-waker function of
  that name. Other callbacks such as `wake_by_ref` are separate.
  **epoll_wait** counts calls including polls with zero timeout.
  None of these counts specifies how long the OS blocked a thread.
- Callgrind 3.24.0 dumped counters on each entry to `Snapshot::take`
  in the same unmodified binary used for timing. The second dump spans
  the first snapshot and the measurement window. It excludes warmup and
  drain. [The replay](../../../bench/sx/client/stream_profile.py) checks
  the client, repeat and start tag, reconciles all self instructions to
  the dump total and requires one `Slot::record` call per measured reply.
  It rejects unexpected task groupings and nested polls. Profiling
  changes scheduling, so its wall time and CPU figures are excluded.

## How often did Linux switch away from the client?

The [scheduler control](scheduler.jsonl) uses the
[opt-in build at `9bb3b6e`](https://github.com/mingley/pure-protobuf/commit/9bb3b6e870864ce012f08a53f3934e3fbb2cfb7d).
It reads the event-loop thread's [scheduler statistics](https://docs.kernel.org/scheduler/sched-stats.html)
and [context switches](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html)
at both ends of each window. CPU, runnable wait and voluntary switches
are per exchange. Involuntary switches are per thousand exchanges.

| Run | CPU µs | Runnable wait µs | Voluntary switches | Involuntary per 1,000 |
|---:|---:|---:|---:|---:|
| 1 | 21.822 / 24.840 | 0.124 / 0.127 | 0.999 / 0.999 | 0.249 / 0.634 |
| 2 | 24.836 / 19.991 | 0.110 / 0.057 | 0.999 / 1.000 | 0.135 / 0.095 |
| 3 | 19.877 / 16.554 | 0.084 / 0.032 | 0.999 / 1.000 | 0.057 / 0.207 |
| 4 | 16.164 / 15.740 | 0.571 / 0.023 | 1.000 / 1.000 | 0.346 / 0.128 |
| 5 | 16.301 / 20.064 | 0.019 / 0.039 | 0.999 / 0.999 | 0.137 / 0.186 |
| 6 | 17.303 / 16.015 | 0.049 / 0.027 | 0.999 / 1.000 | 0.853 / 0.150 |

The 12 diagnostic windows recorded 1,558,388 exchanges. Both clients
had about one voluntary switch per reply. Mean runnable wait stayed
below 0.6 µs per reply across these windows.

Runnable wait is time spent ready to run on the OS run queue. It excludes
time sleeping for a response. A kernel with accounting disabled may
report zero wait. Each observation covers a whole window and cannot
identify when a p99 delay occurred. The rows come from different processes
than the timing pairs. Do not subtract their averages from those timings.

## Reproduce and interpret

Replay the stored files at the repository root with Python 3.10 or newer.

```sh
python3 -B bench/sx/client/stream_profile.py docs/evidence/sx-client-stream
python3 -B bench/sx/client/test_stream_profile.py
```

The [runner](../../../bench/sx/client/profile-stream.sh) uses the same
[host, fixture and generated clients](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client/README.md#environment-and-limits)
as the original client comparison. The server used CPU 0 and each
single-threaded client used CPU 1, with two seconds of warmup and five
seconds of measurement. No CPU quota throttling occurred during either
run. Physical CPU isolation was unavailable. Timing and Callgrind used
the saved [`c360bdf` build](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-client/hashes.txt) on main at
[`7136e43`](https://github.com/mingley/pure-protobuf/commit/7136e43e1bbe29e232913ccb5a353bb46b46aeb2).
The scheduler build's SHA-256 was
`b676d9f9dfb3eac839e93d956f32e5a8e7f50d4c88df20adfe5960390f4d7cfb`.
The [SX revision](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
was reconstructed from pinned pages. A direct checkout, native SX client
and tests at the same offered rate are still needed.

The next check should pair client and server wake-to-run delays with
individual exchange timestamps on isolated cores. Trace the first write
and return of the response to the application. Repeat without tracing
and use the same encoder before assigning the difference to transport.
No production runtime changed in this study.
