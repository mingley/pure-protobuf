# What happens when another stream spends the last unit of budget?

**Keep the production scheduler.** A one-shot wait caught all 111 observed
calls that had budget at admission and none at their first poll. It did
nothing for calls admitted without budget. With a one-slot response
channel, completion p99 got worse in nine of twelve untraced pairs.

[Source · `2f75b7a`](https://github.com/mingley/pure-protobuf/tree/2f75b7a57c42e80085072546963e6cc5d0798a47) ·
[Private trial](late.patch) · [Earlier admission experiment](../rx-10m/README.md) ·
[Server comparisons](../../benchmarks/README.md#grpc-with-the-same-codec)

## What the client observed

The unchanged native client sent one 1 KiB request for four 1 KiB replies,
with eight calls in flight on plaintext loopback. Both sides used Prost.
The client checked status, message count and length. Only the server
switched builds. Each block
balanced four launch positions with two unchanged servers (A/A), another
stock server and the trial (A/B). The [first](pairs-1.json.gz),
[second](pairs-2.json.gz) and [third](pairs-3.json.gz) sets total
**1,920,000 successful calls** with no observed throttling.

Values above 1 favor the trial. Each cell shows the median of twelve
paired ratios. Latency uses stock / trial. Throughput uses trial / stock.
The A/A range shows how far even the unchanged binary moved.

| Case | First decoded reply p99 | Completion p99 | RPC/s | A/A RPC/s |
| --- | ---: | ---: | ---: | ---: |
| Eight slots | 1.023× | 0.995× | 1.021× | 0.878–1.218× |
| One slot | 0.960× | 0.923× | 0.937× | 0.932–1.325× |
| Eight slots, two connections | 1.079× | 1.053× | 0.956× | 0.692–1.204× |
| Unary | — | 0.930× | 0.988× | 0.861–1.201× |

Even at eight slots, the trial won only seven pairs for first response,
five for completion and seven for throughput. The [stock](base-fair.json)
and [trial](trial-fair.json) mixed-load checks completed 870 and 925 bulk
calls, 74 small calls each and both post-drain probes. These two smokes
change both endpoints together. The paired archives include binary hashes.

## What the server did

One test in the [ready set](controls.patch) gives the connection one unit
of Tokio budget. A single ready child starts immediately. With an older
sibling, receiving a response batch or observing end-of-stream uses that
unit. The new child waits until the connection polls again. A second test
covers a busy slot and cancellation before service starts. The trial keeps
one waker per connection and defers at most one child per poll. It leaves
the handler's existing budget check in place.

The [observer](observer.py) uses the same executable for both policies.
Each order sampled 8,192 requests per policy and depth. The slot held
56 and 55 requests. The last charge in those polls was a response batch
54 times and end-of-stream 57 times. All 111 resumed in a later connection
poll and reached the handler check with budget. **765 of the 766** remaining
delays in the trial started with empty budget at admission. At depth one
neither policy ran out at the handler check.

| Eight slots | Depleted handler checks | Queue to admission p99 | Admission to first poll p99 | Queue to headers p99 | Headers to encode p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Stock first](events.json.xz) · stock | 463 | 350 µs | 9.7 µs | 779 µs | 68 µs |
| Stock first · trial | 358 | 295 µs | 7.8 µs | 668 µs | 55 µs |
| [Trial first](reverse.json.xz) · trial | 408 | 230 µs | 8.5 µs | 563 µs | 44 µs |
| Trial first · stock | 453 | 259 µs | 8.0 µs | 446 µs | 49 µs |

Queueing starts with HTTP/2 request headers. Admission adds the child
to the ready set. Submission hands response headers to HTTP/2.
The intervals can select different calls at p99. Changing policy order
reversed the queue-to-headers result. The instrumented timings help
locate the wait and do not set any Tonic or throughput result.

## Replay

From the repository root on Linux with Python 3.11+, Rust 1.100.0,
protoc 35.1 and cached dependencies, run the reports or rebuild with the
[last command](replay.sh). This host used an AMD EPYC 9V74, four CPUs
and two Tokio workers per process.

```sh
d=docs/evidence/rx-10n
python3 -B docs/evidence/rx-10m/pairs.py "$d"
python3 -B "$d/check.py" "$d/events.json.xz"
python3 -B "$d/check.py" "$d/reverse.json.xz"
python3 -B "$d/test_slot.py"
CPUS=0-3 bash "$d/replay.sh"
```

The trial passed 961 library tests, 35 integration tests and four resource
checks. This is a closed-loop local diagnostic. Matched offered load,
a shared latency limit, separate hosts and user-facing capacity remain open.
