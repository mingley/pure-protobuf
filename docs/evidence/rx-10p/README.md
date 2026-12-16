# Do older streams explain slow first replies?

**Only a small share of slow calls overlapped a deferred sibling.** At one
response slot, a repeatable gap remains after the producer starts and the
server begins writing headers. RX-10q should follow the first message
through the response channel and HTTP/2 writer.

[Server benchmarks](../../benchmarks/README.md#grpc-with-the-same-codec) ·
[Reprocessed RX-10o trace](baseline.gz) · [Client write trace](results.gz) ·
[Method and reproduction](GUIDE.md)

## Untraced controls

Both runs used the same [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3)
binaries. A native Prost client kept eight requests in flight on one
loopback connection. Each 1 KiB request body got four 1 KiB replies.
Each run completed 147,456 calls across six blocks, including 49,152
traced calls. Each endpoint had two Tokio workers.

With eight response slots, median paired pbrs/Tonic throughput changed
from 0.838× to 1.138× across runs. Repeating the same binaries gave
0.814× and 1.053×. **None of 24 untraced pairs reached 1.5× throughput.**
Tonic had lower first-decode p99 in 20 pairs. In the second run, tracing
changed median paired first-decode p99 to 1.057× stock on pbrs and 1.489×
on Tonic. The untraced repeats were 0.944× and 1.073× respectively.
Use the traces for diagnosis. Throughput varied even without instrumentation.

## Slow calls with eight slots

We kept the slowest 21 first replies per 2,048-call launch. For pbrs calls
whose own handler never deferred, we checked whether a smaller stream ID
on the same connection was waiting between an exhausted poll and its next
poll. The first eight IDs are grouped separately. Tonic lacks this probe.

| Trace | First eight in tail | Later tail calls with overlap | Later calls outside tail with overlap |
| --- | ---: | ---: | ---: |
| RX-10o | 10 | 4/84 | 1,093/11,668 |
| With client writes | 12 | 6/50 | 1,333/11,661 |

None of the first eight in either group overlapped an older wait.
Overlap alone cannot establish that one call delayed another.

For the 50 later calls, the median time from scheduled start to the first
request HEADERS write was 10.4 µs. The final request write returned at
16.6 µs. From the client kernel accepting the final HEADERS byte to server
queueing, syscall return and entry bound the median to 27.9–32.4 µs.
Queue to admission took 65.9 µs. Headers can arrive before the request finishes.
These per-call intervals overlap and their medians do not add up.

## RX-10q · Follow the first DATA write at one slot

For each later tail call, start the clock at the later of producer entry
and the first response HEADERS write starting. Stop at the first DATA
payload write starting. The producer may still be building the reply.

| Trace | pbrs median | Tonic median |
| --- | ---: | ---: |
| RX-10o | 123.5 µs (109 calls) | 14.4 µs (105 calls) |
| With client writes | 99.9 µs (84 calls) | 12.9 µs (95 calls) |

Next, timestamp the first successful channel send, receive, HTTP/2 DATA
submission and socket write on the same call. Keep the one- and eight-slot
controls, cancellation and backpressure. Require improved untraced p99
and throughput before changing scheduling.

## Offline checks

Run from the repository root with Python 3.11 or later.

```sh
d=docs/evidence/rx-10p
python3 -B "$d/test_overlap.py"
python3 -B "$d/check_results.py"
```

The [checks](check_results.py) verify both compact archives and the
original RX-10o records. The [guide](GUIDE.md) includes the full per-arm
reports and instructions for a new capture.
