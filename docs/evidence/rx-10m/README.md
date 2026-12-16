# Yielding once after server admission

Keep the production scheduler. The [trial](m.patch) reduced the number
of handlers waiting for Tokio to deliver a wake. It failed to improve
completion latency consistently. Other ready handlers can
spend the remaining budget between admission and the first service poll.

[Source · `6892ee6`](https://github.com/mingley/pure-protobuf/commit/6892ee61ae4128dfc67a209dfc7bb79742f556ce) ·
[Previous trace](../rx-10l/README.md) ·
[Server results](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Replay](#replay)

## What reached the client

Three sets of four blocks each used an unchanged native client and
restarted the server for every 10,000 calls. Each block rotated four
launches through balanced positions. Two compared the unchanged binary
against itself (A/A). The other two compared that binary with the trial.
All **1,920,000** calls succeeded. No cgroup throttling was observed.

Ratios above 1 favor the trial. Each entry is the median of 12 paired
ratios. Latency uses stock / trial, throughput uses trial / stock.
The last column gives the range across individual A/A throughput pairs.

| Case | First reply p99 | Completion p99 | RPC/s | A/A RPC/s |
| --- | ---: | ---: | ---: | ---: |
| Eight slots | 1.235× | 0.988× | 1.042× | 0.711–1.213× |
| One slot | 1.186× | 1.142× | 1.045× | 0.699–1.114× |
| Eight slots, two connections | 1.104× | 1.095× | 1.151× | 0.392–1.973× |
| Unary | — | 0.984× | 0.995× | 0.600–1.087× |

At eight slots, first-reply p99 improved in eight pairs and completion
p99 improved in six. The three sets separately gave **1.360×, 1.281×,
0.789×** for the first reply. Two connections reversed direction too.
The [first](pairs-1.json.gz), [second](pairs-2.json.gz) and
[third](pairs-3.json.gz) sets include all positions and per-run quantiles.

The [stock](base-fair.json) and [trial](trial-fair.json) mixed-load
smokes completed 835 and 860 bulk calls, 74 small calls each and both
post-drain probes. The source fields describe the checkout used at launch.
Only the trial executable includes the patch. Its SHA-256 is in each
paired file. The mixed-load smoke exercises both endpoints together.

## What happened inside the server

The steady connection queues each accepted call. The trial checks the
shared Tokio budget immediately afterwards. When empty, it wakes the
connection once and returns pending. On the next poll it proceeds, even
if the budget is still empty. The change leaves the response writer,
deadlines and handler `select!` in place.

The [observer](observer.py) runs both policies in the same instrumented
executable and uses the original [wake checks](../rx-10l/report.py).
It records the budget at admission, the first poll of the child and the
poll that reaches the handler check. Each order includes 8,192 calls per
policy at each depth. Neither policy ran out of budget at the handler
check with one slot. At eight slots the results were as follows.

| Policy order | Handler checks without budget | Queue to admission p99 | Handler check to headers p99 | Queue to headers p99 |
| --- | ---: | ---: | ---: | ---: |
| [Stock first](events.json.xz) · stock | 403 | 280 µs | 339 µs | 480 µs |
| Stock first · trial | 87 | 384 µs | 116 µs | 713 µs |
| [Trial first](reverse.json.xz) · stock | 600 | 200 µs | 488 µs | 630 µs |
| Trial first · trial | 69 | 357 µs | 71 µs | 459 µs |

The queue starts when HTTP/2 receives the request headers. Admission
adds the call to the connection's ready set. Submission passes response
headers to HTTP/2. Percentiles can select different calls. The observer
affects scheduling, so these intervals only help locate the work.

All **343** calls admitted without budget in the trial started in a later
connection poll. All
**156** handlers still delayed at the budget check had budget at admission.
For 155, the budget was empty by the first poll of that child in the same
turn. The last charge came from another stream's response channel in
every one of those 155 cases. There were **81** nonempty batch receives
and **74** end-of-stream receives. One more RPC had budget on its first
poll and ran out by a subsequent poll.

The next test should put a parked sibling that consumes the last unit of
budget ahead of a new RPC in the ready set. Check whether keeping that
RPC ready for a later poll helps without holding back HTTP/2 writes or
moving the delay into the acceptance queue.

## Replay

Run from the repository root. The Python reports require Python 3.11
or later. The shell script rebuilds the private variants on Linux with
Rust 1.100.0, protoc 35.1 and cached dependencies.

```sh
d=docs/evidence/rx-10m
python3 -B "$d/pairs.py"
python3 -B "$d/test_admission.py"
python3 -B "$d/check.py" "$d/events.json.xz"
python3 -B "$d/check.py" "$d/reverse.json.xz"
CPUS=0-3 bash "$d/replay.sh"
```

The [replay](replay.sh) uses the [same load driver](../rx-10j/compare.py)
with Prost messages, plaintext loopback and eight calls in flight.
Each streaming request and each of its four replies carry 1 KiB.
This host used an AMD EPYC 9V74, CPUs 0–3 with a four-core quota and
two Tokio workers per process. [Three private tests](m-tests.patch)
check wake delivery, immediate re-poll and cancellation before dispatch.
All 962 library tests, 35 integration cases and four targeted resource
tests passed on the trial.

These closed-loop diagnostics do not compare Tonic, enforce a common
latency limit or measure capacity on independent hosts.
