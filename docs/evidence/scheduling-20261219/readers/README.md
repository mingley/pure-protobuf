# Small streaming replies on a busy client

[Baseline](https://github.com/mingley/pure-protobuf/commit/eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545) · [Candidate](https://github.com/mingley/pure-protobuf/commit/9561e10120e3a81f6d4b37bf705421830df9aaa3) · [Fixed Tonic server](peer/cases.md) · [Overload traces](trace/cases.md) · [Waiting for a stream ID](overtakes/)

A driver can receive both replies on 256 streams in a single poll.
Even readers that had already registered could lose their connection
to `too_many_data_frames`. The first small frame on each stream has a
reserved slot. Another queued 73-byte frame costs 183 shared units.
The next one after 139 such charges exceeds the 25,600-unit budget.

The default client now gives readers a turn when queued DATA takes
the balance below 6,400. If pressure continues, the driver tries again
as the balance drops below 4,096, 2,048 and each lower power of two.
Without replenishment this gives at most 14 turns. Reads or larger
frames can restore credit. Repeated crossings can therefore yield more
often, even every other frame with alternating 255 and 257 byte payloads.
Servers and explicit budgets keep the old behavior.

The [driver](../../../../pbrs-grpc/src/h2_backend/proto/connection.rs)
polls the yield outside both stream locks. It owns the future, reuses
its allocation after the first crossing, handles GOAWAY first and
continues to flush pending writes. A deliberately stalled yield blocked
a queued shutdown [before](stall.log) at 2b7612f8 and
[passed](resumed.log) at 9561e101. This synthetic test covers a
multi-poll yield. [Tokio](https://docs.rs/tokio/1.53.3/tokio/task/fn.yield_now.html)
may resume the same task first, so there is no guarantee readers run.

## Burst regression

The [peer](../../../../pbrs-grpc/src/h2_backend/response_reserve_tests.rs)
waits for all 256 readers to register before writing the burst.
Readers check both messages and trailers. A PING after the last reply
checks the connection. The two paused-reader controls still get GOAWAY
on the 140th queued second frame, or on the 141st after reading one
stream. Both controls passed every run.

| Revision | Serial, one task | Serial, separate tasks | Serial, two workers | Concurrent, two workers on CPU 2 | Concurrent, two workers unpinned |
| --- | ---: | ---: | ---: | ---: | ---: |
| 59e0a7fb baseline with tests | 0/25 | 0/25 | 25/25 | — | — |
| c27ce808 first yield | 25/25 | 25/25 | 25/25 | — | — |
| 5d121671 single threshold | 25/25 | 25/25 | 25/25 | 96/100 | 99/100 |
| 33911a82 decreasing thresholds | 25/25 | 25/25 | 25/25 | 1,100/1,100 | 1,100/1,100 |
| f47e63c3 bound test | 25/25 | 25/25 | 25/25 | — | — |
| 9561e101 shutdown first | 25/25 | 25/25 | 25/25 | 1,100/1,100 | 1,100/1,100 |

[Serial runs](readers.csv) execute one test at a time. [Concurrent runs](stress.csv)
run the five tests together. Both single-threaded reader arrangements
passed every concurrent run. Keep the [single-threshold results](single/peer/cases.md)
and [traces](single/trace/cases.md) separate. They predate the retries.

## Fixed-server comparison

The [workload and qualification rules](../admission-queue/indexed/RESULTS.md#workload)
match the earlier run. Here the [reference binary](peer/binaries.sha256)
at eb064ec5 supplies both the fixed Tonic 0.14.6 server and the
Tonic client. Each block holds the same peer process across three
clients using Prost 0.14.4. The server advertises 256 concurrent
streams. All six orders run once per case. There are three warmups,
two seconds of offers per client, a drain and separate CPUs for each
endpoint. Client CPU includes warmup and shutdown.

[Raw metrics](peer/reports.jsonl.gz) · [Per run](peer/calls.csv) · [First rejection](trace/cases.md) · [Ordered wakeups](ordered/) · [Wider wakeups](probes/)

With the 10 ms pause the candidate stayed within 1% of the previous
client by paired median RPC/s. Without the pause it fell to 0.930×
(two wins). Below the peer limit it spent more CPU per call than
before in four blocks. At 1,024 calls it used 36.63 µs per call
against Tonic’s 32.15. It led Tonic on throughput in five of those
six blocks. At both 512 and 1,024 with the pause, first-reply and
completion p99 lost to Tonic in every block. At 1,024 the respective
medians were 172.7 vs 63.1 ms and 184.2 vs 79.6 ms.

At 6,500 offers/s the previous client failed 20 calls in one block
with `too_many_data_frames`. Neither the candidate nor Tonic failed
any calls in this run. At 17,000 offers/s the driver rejected 626
candidate offers vs 2,382 before and 2,514 for Tonic. At 25,000 it
rejected 46,589 vs 45,074 and 59,380. None of the 54 scheduled runs
met both the completion and dispatch lag criteria. These counts
cannot establish a latency advantage.

In the separate traces at 25,000 offers/s, 750 of the 1,536 candidate
calls occupying slots at first rejection were waiting for a reply
and 763 had already received one. The other 23 had yet to start.
No trace saw a DATA error. The three extra runs per arm and rate
stay separate from the six comparison blocks.

## Swapping each endpoint

[Prost](prost.md) · [Generated pbrs](pbrs.md) · [Prost samples](prost.csv) · [Generated samples](pbrs.csv)

The two full matrices use the same [release binaries](peer/binaries.sha256).
The candidate binary supplies the Tonic arms here. Tonic always uses
Prost. Eight warmups precede each timed run. Each process has two
workers. CPU pairs 0–1 and 2–3 swap sides after each pair of blocks on
a shared host with a four-CPU quota. RPC/s ratios and wins compare
matched blocks. Fixing the client at Tonic tests the server, and fixing
the server tests the client. CPU in µs per call includes warmup.
CPU and latency columns show the candidate first, followed by Tonic.
The driver omits p99 for counts below 10,000 per block. The full
request reports were checked against the samples before publication.

The Prost pair lost to the previous pair on four replies, eight
replies, eight uploads and pipelined streaming. The generated pair
lost on 128 replies, both upload lengths and ping-pong. Neither
pair lost a median to Tonic, yet the Prost server lost two medians
against a fixed client and the generated server lost three. The
generated client lost the 128-reply median against a fixed server.

Eight requests of 1,024 bytes produce an aggregate count of 8,192.
The reply encodes that count as `08 80 40`, plus the five-byte gRPC
prefix. Even splitting every byte into a separate DATA frame on all
eight calls would use at most 8 × 7 × 255 = 14,280 shared units after
the first reserved frame per stream. The first yield requires spending
more than 19,200. These whole-binary comparisons include changes to
code and data layout. This workload cannot explain a slowdown through
an executed reader yield.

## Longer upload runs

The initial matrix exposed an eight-request upload loss in all six
Prost blocks against the previous pair. To check it, we kept all nine
combinations of clients and servers for both codecs. We raised the call
count from 16,384 to 65,536, warmups from eight to 64 and blocks from
six to eight. The warmed process CPU totals include the same number of
calls on each side of each comparison.

[Paired changes](uploads.md) · [Prost](uploads-prost.md) · [Generated pbrs](uploads-pbrs.md)

For Prost the paired loss shrank from 37.4% (zero wins in six)
to 1.3% (four wins in eight). With a fixed Tonic server, replacing
just the client cost 22.4% in the short run and 5.8% in the longer
one. Client CPU rose 60.8% in the first comparison and fell 1.0%
in the second. The [client counters](client-usage.csv) include
startup, warmup and shutdown. Voluntary context switches per measured
call with that server rose from 0.965 to 1.293 in the short run.
In the longer run they moved from 1.073 to 1.057. Process switches
cannot tell us which Rust tasks were woken.

For generated pbrs the longer comparison still lost 5.0% against
the previous pair (three wins in eight), with client CPU up 5.8%
and call p99 up 3.8%. Replacing the client against Tonic cost 6.4%.
Replacing the server with a fixed Tonic client cost 9.4%. Both
native pairs beat the Tonic pair in all eight longer blocks. Keep the
short and long comparisons separate. They change both run length and
warmup and share the same host. The [worker comparison](workers/)
changed one client setting at a time and repeated the same binary.
The previous losses varied. Repeat on independent hardware before
attributing them to a revision.

## Verification

The [default tests](tests.csv), [all-feature library](all-features.log.gz),
[strict-provenance Miri](miri.txt) and [interop checks](interop.csv)
cover 9561e101. The 27 default binaries passed 1,545 tests and ignored
two standalone campaigns. All 1,181 all-feature library tests and 93
targeted Miri checks passed. Interop passed 155 cases. The 34
unsupported cases comprise 32 compression combinations and two
Tonic-client cancellations after the first reply. The [newer Tonic
harness](../tonic-cancel/) covers both cancellation cases. Both retry clients
made seven calls in nine attempts against the Go peer, covering ordered
replay, pushback, throttling, recovery and overflow.

The [intermediate suite](single/tests.csv) and [peers](single/interop.csv)
cover 5d121671.
Run the [same 27 test binaries](../README.md#returning-credit-and-waking-blocked-senders)
and [short campaigns](../admission-queue/indexed/CHECKS.md) on
each clean revision. The short [HTTP/2 soak](current-h2-soak.json.gz)
and [mixed campaign](grpc-resource-campaign.json.gz) run in debug mode.
The HTTP/2 run completed 544 observed streaming calls in 136 cycles.
The mixed run completed 72 in 18 cycles. At all 154 drains, tracked
client and server bytes, byte permits and active streaming calls
returned to zero, with one live Tokio task. These counters exclude
retained capacity and allocator overhead. The 24-hour qualification
remains open.

```sh
cargo test --locked -p pbrs-grpc --all-features --lib -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --all-features --lib --tests -- -D warnings
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance" \
  cargo +nightly miri test --locked -p pbrs-grpc --lib -- \
  'proto::streams::streams::retirement_tests::' 'proto::streams::counts::tests::admission_' \
  'reader_turn_' 'response_reserve_tests::miri' --test-threads=1
```

## Replay

Linux x86-64 on a shared AMD EPYC 9V74, Rust 1.100.0. The workspace
locked Tokio 1.53.3 and the RPC bench locked 1.53.1. Use an idle host,
four available CPUs, a checkout with the listed history and separate
output directories. Build the peer tools as in the
[interop instructions](../admission-queue/indexed/CHECKS.md).
Run from the repository root.

```bash
r=docs/evidence/scheduling-20261219/readers
python3 -B "$r/verify.py"
# While this revision supplies the benchmark overview, also check the published rows.
python3 -B "$r/verify.py" --current
export PBRS_BENCH_LOCK=/tmp/pbrs-bench.lock
bash "$r/replay.sh" readers
bash "$r/replay.sh" single
bash "$r/replay.sh"
bash "$r/overtakes/replay.sh"
```

Each invocation prints its output directory. Pre-fix bursts can fail
and multi-worker outcomes depend on the scheduler. The archived tables
come from the recorded runs. The replay uses the same workload and
checks without requiring identical outcomes.
