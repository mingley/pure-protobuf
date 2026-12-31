# Run a lone ping-pong on the connection tasks

With idle CPUs, thread wakeups set the pace of a ping-pong, not the work per
message. Counting futex, eventfd and epoll calls and the stacks behind them
found two sources in our code.

**Stream lock.** Each message slept on the connection's lock 0.6 times on the
client and 0.9 times on the server, against 0.25 in Tonic. The lock now
retries up to 100 times before it sleeps, as the standard mutex does.

**Handoffs in each call.** With one call in flight, the client upload task,
the server's writer task and a yield before the first reply each woke a
second runtime thread, about 1.2 times per call on each side. Now a bidi
stream that has the connection to itself runs on the connection task at both
ends. It moves to its own task when its polls average more than 10 µs. The
client also moves the upload when a second stream opens. The server stops
extending the first call's budget when a second one suspends. A client with
a binary log keeps the separate task, because a log sink may block.

Eight 1 KiB ping-pongs per call on a shared four-CPU Linux host, over
loopback. Tonic uses Prost, ours generated pbrs. Ratios are medians of paired
blocks against Tonic at both ends. Before is f34f94c.

| Two CPUs per endpoint | Before | Now | Blocks won | Our server only | Our client only |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 call in flight | 1.08× | 1.650× | 8/8 | 1.250× | 1.216× |
| 8 calls, 1 connection | 1.00× | 1.156× | 8/8 | 1.063× | 1.096× |
| 64 calls, 4 connections | 1.13× | 1.262× | 8/8 | 1.087× | 1.066× |

| One saturated side | One server CPU | One client CPU |
| --- | ---: | ---: |
| 1 call in flight | 1.379× | 1.339× |
| 8 calls, 1 connection | 1.243× | 1.185× |
| 64 calls, 4 connections | 1.712× | 1.467× |

The before column comes from an earlier four-block run. In direct runs of
near-final builds against the old one, one call in flight gained 34% (10/10 blocks) and eight
calls 11% (10/10). Eight-message uploads gained about 31% at 8 and 16 calls
(6/6). One 64 KiB ping-pong at a time reached 2.17×. Unary calls kept their
1.96× and 1.95× leads at 1 and 64 calls.

## Still behind

Calls of 200 ping-pongs, four at a time, are at 0.978× of Tonic (2/8 blocks),
the same as before. The likely cause is a second runtime thread that stays
awake and takes over the socket. With one runtime thread per
endpoint both stacks run this shape about 1.7 times as fast, ours at 13,500
and Tonic at 12,800 calls per second for eight-message calls.

## Rejected

- Running every bidi writer on the connection task gave 0.99 to 1.01× at eight
  calls, against 1.14× or more without it. Encoding then blocks reading, and
  handlers still wake the second thread. This is why placement depends on
  having the connection alone.
- Hosting every client upload on the driver fell to 0.996× at eight calls.
- Holding reader wakes until the whole read was dispatched changed nothing.
- Deferring all but one reader wake lost 7% at eight calls.
- Passing readers along one at a time over an eventfd cut CPU by a third and
  throughput by 22%. The other thread still held the I/O driver.
- Client-side gathering lost 10% at eight calls.
- 300 lock retries were no better than 100.

## Replay

Build `rpc-bench` before and after. Then run from the repository root on an
idle host with CPUs 0 to 3. [results.txt](results.txt) has the final rows.

```sh
pairs="t=tonic/prost/tonic/prost,now=native/pbrs/native/pbrs:$after:$after"
python3 docs/evidence/lone-pingpong-20261231/matrix.py "$before" "$before" \
  8 0.3 bidi:8:1024:1:1:0,bidi:8:1024:8:1:0,bidi:8:1024:64:4:0 "$pairs" mode=idle
```
