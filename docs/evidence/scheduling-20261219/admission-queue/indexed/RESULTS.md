# Client behavior under a stream limit

[9e188dc0 vs 48abf11b and Tonic](peer/cases.md) · [126 client runs](peer/calls.csv) · [Reports](peer/reports.jsonl.gz) · [Binaries](peer/binaries.sha256)

[Intermediate build 54f2b2fa](batch/peer/cases.md) · [Individual runs](batch/peer/calls.csv) · [Reports](batch/peer/reports.jsonl.gz) · [Binaries](batch/peer/binaries.sha256)

[Rebuild and replay](README.md#replay) · [Admission tests and resource checks](CHECKS.md)

## Findings

At 1,024 concurrent calls the indexed client completed 1.091× as many
calls per second as 48abf11b and 1.060× as many as Tonic by median
paired ratio. It led both in six of six blocks. Median CPU per call
fell from 63.23 to 40.13 µs. Tonic used 35.91 µs. First-reply p99
fell from 187.024 to 175.446 ms, still far above Tonic's 57.216 ms.

At 512 calls the indexed build improved throughput against both peers
but lost first-reply p99 to the old client in five blocks and to Tonic
in all six. At 128 it split throughput wins with the old client and
lost first-reply p99 in four blocks. With the pause removed it lost
first-reply p99 to Tonic in all six blocks. Indexed throughput in that
control ranged from 46,900 to 85,200 calls/s rounded to hundreds.
The median of the paired throughput ratios favored indexed against
both peers while its median rate was lower than either. Treat that
comparison as inconclusive.

| Offered/s | Offers per client | Before rejected | Indexed rejected | Tonic rejected |
| ---: | ---: | ---: | ---: | ---: |
| 6,500 | 78,006 | 0 | 0 | 161 |
| 17,000 | 204,000 | 2,213 | 1,127 | 5,020 |
| 25,000 | 300,000 | 49,344 | 46,396 | 59,781 |

All offers were issued in this comparison. No dispatched calls failed.
The driver rejected work when all 512 permits were held. No scheduled
run qualified for a latency comparison, even at 6,500 offers/s. Peak
lag for the indexed client there reached 8.753 ms. The rejection
counts are sensitive to stalls on this host. In the separate
[intermediate study](batch/peer/cases.md) at 17,000 offers/s Tonic
rejected only 881 and the intermediate build rejected 2,450.

The intermediate study also recorded 19 `too_many_data_frames` errors
on the **old** client at 17,000 offers/s in block 3. All 32,722 dispatched
calls recorded a first reply. The same failure occurred with the new
client in the [overload trace](#first-rejection).

## Workload

One fixed Tonic 0.14.6 server and one HTTP/2 connection. All endpoints
use Prost 0.14.4. Both native clients use the same harness and settings.
The Tonic client and fixed server use the same 48abf11b binary throughout.
The server advertises [256 streams](../../../../../rpc-bench/src/process.rs).
In each case the same server process handles three successive clients.
Six blocks cover every order. Cases shuffle within a block. Separate
runs compare the intermediate build. Do not pool the two comparisons.

The [driver](load.py) pins the server to CPUs 0–1 and each client to
2–3 with two Tokio workers per process. Each run starts a new client,
warms up three calls, then measures for two seconds plus drain. The
server sends two 64-byte replies, with a 10 ms pause before the second
unless noted. Each client checks the response lengths. Traffic is
plaintext over loopback. The host is shared with a four-CPU quota.
All timed processes run without allocation or profile instrumentation.

| Load | In-flight limit | Admission |
| --- | ---: | --- |
| below | 128 | Closed loop |
| double | 512 | Closed loop |
| quad | 1,024 | Closed loop |
| no-gap | 512 | Closed loop, no pause |
| light | 512 | 6,500 offers/s |
| scheduled | 512 | 17,000 offers/s |
| overload | 512 | 25,000 offers/s |

[Tonic's Channel](https://docs.rs/tonic/0.14.6/src/tonic/transport/channel/mod.rs.html#55-68)
uses a background service with a Tower buffer. [Hyper 1.11.0](https://docs.rs/hyper/1.11.0/src/hyper/proto/h2/client.rs.html#735-767)
checks readiness again after opening a request. [h2 0.4.19](https://docs.rs/h2/0.4.19/src/h2/client.rs.html#372-377)
waits for a pending stream to open. The native client instead checks the
peer limit before assigning an ID and wakes blocked callers on capacity
changes. Changes to wake order may affect tails even if filling a queue
is cheap. The load test cannot attribute latency to a particular layer.

The closed loop starts a new request when another finishes. The
scheduled runs place the first offer at zero and advance by the nearest
whole nanosecond period until the two-second boundary. They schedule
13,001, 34,000 and 50,000 calls respectively per client and block.

## Reading the comparisons

[Breakwater, section 3.3](https://www.usenix.org/conference/osdi20/presentation/cho)
describes the latency cost of waiting for server credit. Here the
first-response timer includes waiting for admission, writing the request,
server processing and decoding the first reply. The deliberate pause
affects completion and subsequent calls competing for a stream.
First response is an end-to-end observation. It cannot isolate the time
inside the queue.

The [reporter](compare.py) checks offered, dispatched, started and
completed counts and the number of first replies. It preserves rejected
and missing offers separately. Metrics include client process CPU from
start through shutdown, including warmup, per successful RPC. First
reply and end-to-end latency both start at the scheduled time. Pairs
require all offers to succeed in each arm. Scheduled pairs also require
maximum dispatch lag at or below 10% of median completion time in each
arm. We initially checked median lag. To enforce the
[benchmark contract](../../../../benchmark-contract.md#41-coordinated-omission-prevention)
on every offer, the published tables use the stricter maximum.
Raw driver quantiles on partial runs describe survivors. The tables
omit these latency comparisons. The paced workload is especially sensitive to timer granularity
and does not establish general throughput or overload recovery.

## First rejection

[Separate traced runs](trace/cases.md) · [First-rejection reports](trace/reports.jsonl.gz)

The [trace](saturation.py) follows all 512 permit holders at the first
rejection in each affected run. Three rotations cover each client position
once at both higher rates. The [validator](../../../upload-20261219/holders.py)
checks event order and classifies transitions during the failed permit
check as overlaps. A started task waiting for its first reply may still
be waiting to send. The trace does not distinguish connection admission,
request transmission, server delay or decode within that stage.
Tracing adds bookkeeping. These runs are separate from the timing tables.

At 25,000 offers/s all three clients rejected work in all three runs.
Of 1,536 indexed callers holding permits at first rejection, 33 had
yet to start, 737 were awaiting a first reply and 765 had received one.
One transition overlapped the check. No finished task was waiting to
return its permit. Waking callers sooner cannot free the permits held
through the delay between replies.

One indexed run at that rate rejected 7,073 offers in the load driver.
Of the 42,927 dispatched, all recorded a first reply, 42,891 succeeded
and 36 failed with `UNAVAILABLE` and `too_many_data_frames`. The
[controlled peer](CHECKS.md#two-unread-replies) reproduces the same
connection error. The trace does not record frame boundaries or
outstanding charges. It cannot establish the exact sequence behind
the 36 errors or attribute them to the queue change.
