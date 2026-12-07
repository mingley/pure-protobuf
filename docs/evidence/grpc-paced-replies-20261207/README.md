# First reply and stream completion with paced gRPC servers

At 200 offered RPCs/s with three 10 ms waits between four replies, median first-reply latency was 1.524 ms for native and 0.936 ms for Tonic. Median whole-stream latency was 34.729 ms and 34.147 ms, respectively. Tonic had the lower first-reply median at both gap settings. Native had lower first-reply and whole-stream p99s in all three paced pairs and two of three burst pairs. The shared-host generator also showed larger scheduling lag in the paced Tonic cells. Isolating the cause of those tails requires a separate measurement. [Per-cell results](cells.json)

| Median of three cell results | Burst native | Burst Tonic | 10 ms native | 10 ms Tonic |
|---|---:|---:|---:|---:|
| Scheduled arrival to first reply, p50 / p99 (ms) | 1.349 / 2.601 | 0.953 / 25.422 | 1.524 / 2.261 | 0.936 / 24.831 |
| Scheduled arrival to completion, p50 / p99 (ms) | 1.355 / 2.604 | 0.966 / 25.423 | 34.729 / 36.814 | 34.147 / 83.834 |
| Dispatch to completion, p50 / p99 (ms) | 0.110 / 0.564 | 0.172 / 18.565 | 33.368 / 35.195 | 33.399 / 65.812 |
| Generator lag, p50 / p99 (ms) | 1.193 / 2.152 | 0.748 / 8.728 | 1.415 / 1.912 | 0.805 / 14.878 |
| Server / client CPU (ms per 512-call cell) | 30 / 74.906 | 50 / 77.946 | 90 / 98.028 | 120 / 91.943 |
| Server / client CPU (µs per successful RPC) | 58.6 / 146.3 | 97.7 / 152.2 | 175.8 / 191.5 | 234.4 / 179.6 |

All 6,144 offers were dispatched, completed successfully and produced a first-reply sample. The client validated 24,576 replies, four per successful call. Each column covers 1,536 calls. Failures, timeouts, admission rejections, unstarted and unfinished calls were zero for each column. The cgroup reported zero throttling during each cell. Paced first-reply p99 ranged from 2.074 to 2.301 ms for native and 22.013 to 30.050 ms for Tonic. One burst pair reversed the p99 order, with first-reply p99 at 1.600 ms for native and 1.320 ms for Tonic. Each cell has 512 samples, and the three cell percentiles receive equal weight. [Capture](cells.json) · [Summary calculation](report.py)

## What the screen measures

A native client made one plaintext loopback HTTP/2 connection to either the native or Tonic server. Both peers used Prost 0.14.4 and the same generated request and response types, identity compression, default fixed windows and the same application reply builder. Tonic was 0.14.6 and Tokio was 1.53.1. Each offered call requested four 1,024-byte reply bodies and sent a 1,024-byte request body. Both peers validated the full deterministic noise bodies (seed 7). The client counted decoded replies to EOF and checked final status. A short or extra stream, wrong body or non-OK status fails the call. [Native client](../../../rpc-bench/src/native_prost.rs) · [Server reply producer](../../../rpc-bench/src/main.rs)

Each cell started fresh endpoint processes. The native client scheduled 512 offers at a constant 200 RPC/s with a maximum of 32 in flight. The handler made its first reply immediately eligible and inserted an application delay of either 0 or 10 ms before each of the three remaining replies. Each gap ran three paired blocks. The run order, exact flags, counts, percentiles, histograms, status errors and process CPU are in the raw capture. A fixed offered rate tests behavior at that load. Saturation throughput and general server rankings require separate measurements.

First-reply latency starts at the generator's scheduled arrival. The client reads the clock when it receives the first decoded reply and keeps that sample only if body validation succeeds. Full-stream latency starts at the same scheduled arrival and ends after the final status and reply count check. Generator lag runs from scheduled arrival to dispatch. Service latency runs from dispatch to completion and includes the three application waits in paced cells. Percentiles summarize each distribution independently. Per-call intervals require paired timestamps. [Load generator](../../../rpc-bench/src/load.rs) · [Native client measurement](../../../rpc-bench/src/native_prost.rs)

The native client and each server shared logical CPUs 0 and 1 on an AMD EPYC 9V74 Linux 6.18.64 host with a four-CPU cgroup quota. Each endpoint used two Tokio workers. The host was shared with other workloads. Whole-client CPU includes client startup and final reporting. Server CPU covers the client process interval and is quantized in 10 ms ticks. The capture also records CPU throttling for the entire cgroup in each cell. The shipping build disabled allocation counting. Allocations, peak throughput, other codecs, TLS and wide-area networks were unmeasured.

## Replay

To recompute the summary from the checked-in capture, run
`python3 docs/evidence/grpc-paced-replies-20261207/report.py docs/evidence/grpc-paced-replies-20261207`
from the repository root.

Use a clean checkout at the pinned source for building and verification. Keep the runner and outputs outside that source. The workflow validates the build record, feature set, build logs, executable hash, source tree and both lockfiles. Choose a fresh output directory for each run.

```sh
SOURCE=66340c3021f9217a228f3f4fc051461b5f2f30b0
REPO=/path/to/clean/checkout
EVIDENCE=/path/to/this/evidence
python3 "$REPO/scripts/build-rpc-bench.py" --source "$SOURCE" --no-allocation-counts --output /tmp/paced-build
python3 "$EVIDENCE/screen.py" "$REPO" /tmp/paced-build /tmp/paced-results --cpus 0,1
python3 "$EVIDENCE/report.py" /tmp/paced-results
```
