# What ran while the handler waited for its wake?

**In 118 of 121 waits, the client started and finished another RPC before
Tokio dispatched the waiting handler's wake.** In each case the original
server worker polled the other service through header submission. In a
separate group of 18 slow calls without handler deferral, the client had
already read **the entire response including trailers** before half the
time to the first decoded reply had elapsed.

This replays the two [RX-10t captures](../../rx-10t/reader/README.md)
at [525860a](https://github.com/mingley/pure-protobuf/tree/525860a3da24bd3d6e6dfd247827aec976c593e3).
They used the default interval, eight slots and no pacing. These calls
cannot be joined to the [untraced interval experiment](../README.md).

## Deferred handlers

Start the wait when the depleted service poll ends. Stop at that child's
tagged wake dispatch. On **all 121** calls, the original worker spent
measurable CPU on later requests during the wait. The wait exceeded
half of both first-reply and final latency on 111 calls.

| Capture | Calls | Dispatch wait | Other service CPU | CPU / wait | Other RPCs completed within wait | Dispatch to next poll |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [First](results.gz) | 73 | 945.55 µs | 236.10 µs | 24.71% | 24 | 13.67 µs |
| [Repeat](repeat.gz) | 48 | 838.67 µs | 245.81 µs | 27.65% | 22 | 15.97 µs |

All values after the call count are medians over individual waits.
Count later requests from [RX-10u](../../rx-10u/deferred/README.md)
that entered the server queue during the wait. Keep only single service
polls wholly inside complete later connection polls on the original
thread. Sum their disjoint [thread CPU intervals](../../rx-10i/marks.rs)
through header submission. Count a completion only if the client also
started and finished the RPC strictly within the wait.

This is a lower bound on recorded worker CPU during each wait. It includes
probe cost and excludes transport work outside those service polls. The
remaining wall time can include other work or preemption. Waits can
overlap. The delayed RPC's own service polls through headers took a median
5.49 and 4.37 µs of CPU respectively.

## Writes and client delivery

From first HTTP/2 DATA submission, the median time until the socket
accepted the first payload byte was bounded by 14.80–21.51 µs and
17.78–24.63 µs for the deferred calls. The bounds use entry and return
of the successful write. They include any wait for flushing. The trace
has no separate timestamp for the flush decision. For 116/121 calls,
the first HEADERS byte, first DATA payload byte and last trailer byte
had distinct write entries. A write can serve multiple streams.

For the [18 other calls](../../rx-10u/README.md), the corresponding
write bounds were 9.61–14.58 µs and 11.40–16.66 µs. From the socket read
that completed the trailers until first decode, the median remaining
time was 859.33 and 1,170.36 µs. This includes client processing and
scheduling. The trace cannot distinguish task wake, poll and decoder time.

## Does the delay extend to completion?

RX-10u selected the 21 slowest first replies of 2,048 per traced native
launch, excluded the first eight stream IDs and separated handler deferrals
from calls spending over half their latency after the first complete frame
read. Rank completion independently over all 2,048 calls by elapsed time,
breaking ties by stream ID. **110/121 deferred and 15/18 other calls** also
ranked among the 21 slowest completions.

The benchmark's first and final p99 medians across six traced native
launches were 725 and 768 µs, then 993 and 995 µs. The ranks above use
the [per-call probe](../../rx-10o/prepare_pair.py), with slightly different
timestamp boundaries. Each launch was below the 10,000-sample threshold.
These short closed-loop observations cannot establish a speedup.

## Replay

From the repository root with Python 3.11 or newer, run

```bash
d=docs/evidence/rx-10v/dispatch
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/test_dispatch.py"
python3 -B "$d/dispatch.py"
```

[Export](dispatch.py) checks all raw launches against RX-10t and the
selected worker turns against RX-10u. Each archive pins the corresponding
RX-10u file and stores completion ranks and per-stream witnesses by
launch. Times are ns relative to the selected call's start, except CPU
and completion durations. Offline replay checks joins and clocks. Only
the raw files can establish completeness. With the matching RX-10t
`results-raw.gz` and `repeat-raw.gz` under `$raw`, re-export to an empty
directory with `python3 -B "$d/dispatch.py" "$raw" "$out"`.
