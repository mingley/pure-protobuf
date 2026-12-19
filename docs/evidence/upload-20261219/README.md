# Kernel and RPC experiments · December 19, 2026

[Results](../../benchmarks/README.md) · [Every case](cases.md) · [Replay](../../benchmarks/running.md) · [Open work](../../gap-audit.md)

These are local development measurements on a shared Linux x86-64 host
with four CPUs of quota. Timed runs were serialized with builds excluded.
The RPC comparisons use separate processes, one connection, identity
compression and 1 KiB payloads. Both endpoints use two workers except
in the [client worker experiment](cpu). CPU masks swap between 1–2
and 3–4. All CPU times include warmup.

## Reproduce the comparisons

Use the [replay commands](../../benchmarks/running.md) from the repository
root. The previous build in each comparison is [94a5e8b8](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85).
The [binary hashes](binaries.sha256) identify the local executables.
Build paths, toolchains and linking can change those hashes.

| Tested code | Data | Coverage |
| --- | --- | --- |
| [3d7b081a](https://github.com/mingley/pure-protobuf/commit/3d7b081a2875b8d0c5a945ed710df6961032a6d3) · `inline` | [CPU](kernel.csv.gz), [allocations](kernel-alloc.csv), [live bytes](held.csv), [versions](kernel-versions.txt) | 280 cases, ten blocks, five timed builds |
| [41c2c2a1](https://github.com/mingley/pure-protobuf/commit/41c2c2a19764dc5e10869b199115161df9f9e970) · `final-rpc` | [Prost](prost.csv), [pbrs](pbrs.csv), [longer runs](factorial.csv) | Nine workloads, nine pairs, six blocks per codec. Six longer checks use four native pairs and eight blocks. |
| [8d143e42](https://github.com/mingley/pure-protobuf/commit/8d143e42eecc06889c7a6dbcf983b0f4760135c4) · `measured` | [Untraced](scheduled.csv), [admission](admission.csv), [active calls](holders.csv) | Two arrival rates. Separate traces use a fixed server. |
| 8d143e42 · pacing | [Linux timerfd](timer) | 112 windows with both clients and servers, ready tasks and slow controls. All complete RPC runs exceeded the lag limit. |
| 94a5e8b8 · `base` | [Packed reads](#packed-integers) | Shipping decoder, rejected patch and Prost. Compare the shipping column with Prost. |

The RPC tests predate one inlining hint on `RepeatedView::get`. The
scheduled tests also predate the client wake and blocked DATA fixes.
See [compatibility](../../status.md#protobuf-compatibility) for all
protobuf profiles, including the unregistered failure and skipped cases.

## HTTP/2 stream lock

The Linux stream lock asks the kernel to wake a waiter when a holder
observes contention at unlock. [Competitive spinning](https://doi.org/10.1145/121132.286599)
suggests waiting briefly for a short operation to finish before parking.
[Blocking synchronization](https://www.usenix.org/conference/atc17/technical-sessions/presentation/kashyap)
also describes how spinning threads can impede the holder. We tested
both short exchanges and long streams.

The [32-probe experiment](spin.patch) uses relaxed loads and a single
acquire attempt on release. Once a waiter may have consumed a wake, it
retains the contended state to pass the wake to any sleepers. Compare
[Rust's futex mutex](https://github.com/rust-lang/rust/blob/1.95.0/library/std/src/sys/sync/mutex/futex.rs)
and [Drepper, pages 5–6](https://www.akkadia.org/drepper/futex.pdf).

[Eight blocks](spin.csv) swap one native endpoint at a time relative to
[94a5e8b8](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85).
All four pairs use Prost and the same call count and CPU placement in a
block. Rate changes are medians of within-block RPC/s ratios. The last
four columns use both patched endpoints. Positive CPU and p99 values
mean higher cost.

| Work | Client only | Server only | Both | Wins | Client CPU | Server CPU | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | +12.4% | −8.2% | −1.0% | 4/8 | +13.1% | +0.2% | +17.3% |
| Replies × 128 | −8.9% | −14.1% | −13.7% | 3/8 | −7.1% | +16.4% | +46.1% |
| Upload × 8 | +16.0% | −10.5% | +34.4% | 6/8 | −24.5% | −14.2% | −12.3% |
| Upload × 128 | −2.3% | −7.2% | −12.5% | 1/8 | +8.5% | +21.2% | +16.7% |
| Ping-pong × 8 | +5.9% | +11.6% | +22.1% | 7/8 | −16.4% | −13.3% | −20.2% |
| Pipeline × 128 | +2.7% | +7.8% | +5.6% | 6/8 | +1.7% | −7.2% | −15.9% |

Long uploads and replies lost throughput, so the spin loop stays disabled.
An [additional upload control](anchor.csv) compared
[707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a)
with 94a5e8b8. The two builds have identical gRPC and benchmark sources
but different kernel sources. Swapping both processes gained 3.2% with four
wins in eight blocks. Swapping only the client gained 8.2% and swapping
only the server lost 18.9%. This limits attribution of any isolated change.

Run the [factorial driver](../kernel-rpc-20261219/factorial.py) from
the repository root with release binaries built as in [the gRPC replay](../../benchmarks/running.md#grpc).
Apply each experimental patch separately to 94a5e8b8 with `git apply`.
For the control, set the driver's `WORK` list to `[("client_stream", 8, 32768)]`.
Recompute the deltas with `python3 report.py anchor.csv spin.csv` here.

[Syscall counts](traced.csv) include every thread and all futex operations
from process start through teardown. In four blocks of 2,048 ping-pongs,
the median number of futex calls per RPC fell from 8.50 to 6.09 on the
client and from 6.61 to 5.43 on the server. Both dropped in every block.
For short uploads the counts fell in three client blocks and two server
blocks. This check includes unrelated locks. Tracing changes scheduling
and provides no timing evidence.

```sh
data=docs/evidence/upload-20261219
python3 "$data/futex.py" "$run/before-rpc" "$run/spin-rpc" "$run/traced"
```

### A single recheck before parking

A [second variant](cas.patch) checks once after a failed acquisition and
skips the spin loop. [Eight paired blocks](cas.csv) used the same base
and driver. Short uploads split four wins each way. The 128-message
upload lost 14.6% with only the client changed. This also stays disabled.

| Work | Client only | Server only | Both | Wins | Client CPU | Server CPU | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | +30.7% | −10.1% | +12.8% | 6/8 | −9.8% | +5.6% | −7.0% |
| Replies × 128 | +28.1% | +17.1% | −2.0% | 4/8 | +0.8% | −2.1% | −9.6% |
| Upload × 8 | +4.2% | −8.7% | −4.6% | 4/8 | +9.3% | −1.2% | +2.2% |
| Upload × 128 | −14.6% | +4.9% | +4.8% | 5/8 | +5.1% | −13.2% | −4.4% |
| Ping-pong × 8 | +0.7% | −1.0% | +1.6% | 5/8 | −1.6% | −1.6% | +4.3% |
| Pipeline × 128 | +1.2% | 0.0% | −3.8% | 3/8 | −0.7% | −3.9% | +11.8% |

## Final receive on a closed response queue

The [server experiment](eof.patch) checked whether the producer had
closed the channel and returned all permits after a flush. It avoided
a final receive when completion was certain. The [216 measurements](eof.csv)
include all client and server pairs with Prost, the first validated reply
and end-to-end latency. The two columns below hold the client fixed
and change only the native server. Wins count blocks with higher RPC/s.

| Replies | 94a5e8b8 client | Wins | Tonic client | Wins |
| --- | ---: | ---: | ---: | ---: |
| 2 | +2.4% | 5/6 | +4.7% | 4/6 |
| 4 | −11.0% | 1/6 | +2.7% | 5/6 |
| 8 | −10.9% | 1/6 | +4.5% | 4/6 |
| 128 | +4.3% | 4/6 | −13.9% | 1/6 |

The shortcut stays disabled. Even replacing only the native client,
whose source was unchanged, moved the four-reply result by −12.6%.
Treat these results as a screen on a shared host.

```sh
python3 bench/rpc.py "$run/eof-rpc" "$run/eof" --before "$run/before-rpc" \
  --cpus 1,2 3,4 --blocks 6 --warmup-rpcs 8 --shape server_stream --first-response
python3 bench/tables.py rpc "$run/eof/samples.csv" --blocks 6 --check-runs
python3 "$data/report.py" "$data/eof.csv"
```

## Waking the HTTP/2 driver

The connection waker can run code that acquires the stream and send
buffer locks. The [regression test](../../../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs)
found a lock held by the caller at the first callback. Both request
admission paths now publish the handles and drop both locks before
invoking the waker. Failed admission leaves the waker registered.

[Eight blocks](wake.csv) used the same driver as the lock experiments
and the runtime at [cba9f735](https://github.com/mingley/pure-protobuf/commit/cba9f735cdc3e08967061b9c31c602aecacf4a12).
The next commit only closes the mock peer after the assertions. The
server-only column is a control because request admission runs on the
client. Replacing only the server binary moved one median by 18.3%.
We kept the fix for correctness. These results give no reliable speedup.

| Work | Client only | Server only | Both | Wins | Client CPU | Server CPU | p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | −9.9% | −8.1% | −0.5% | 4/8 | −5.4% | +2.1% | +17.5% |
| Replies × 128 | +9.3% | −3.0% | +13.7% | 5/8 | +5.8% | −7.2% | −24.1% |
| Upload × 8 | +1.6% | +4.1% | +2.5% | 4/8 | +7.8% | +12.2% | −7.0% |
| Upload × 128 | +0.3% | +2.4% | −2.4% | 4/8 | −2.0% | −12.3% | −9.8% |
| Ping-pong × 8 | −1.2% | +15.1% | +4.8% | 5/8 | −5.5% | −7.0% | −11.4% |
| Pipeline × 128 | −1.0% | +18.3% | +12.6% | 5/8 | −12.5% | −3.7% | +13.6% |

## Materializing a verified message

A verified frame stores each field's values together. Building mutable
storage can install a repeated field immediately. Ordinary merges still
track interleaved byte runs and preserve a valid prefix on malformed input.

The [first run](kernel-first.csv.gz) used [857d6c35](https://github.com/mingley/pure-protobuf/commit/857d6c350cc8ec40fe264032bf8d9ff2d5a70684)
against 94a5e8b8 and three [Google builds](kernel-first-versions.txt).
All ten mutable parses had a paired median above 1× against 94a5e8b8.
The small GoogleMessage1 proto3 case split five blocks each way.
FASTTABLE won every mutable parse. [Allocation counts](kernel-first-alloc.csv)
show 30 requests for the typical GoogleMessage2 tree and one for its
read-only parse.

The same binary included direct cursors for fixed and variable strings.
Standalone scans gained on 17 of 22 arrays. Mixed widths, interleaved
fields and a single eight-byte field lost all ten blocks, at 0.88×,
0.95× and 0.94×. The direct layout alone did not consistently move
the per-record dispatch out of the loop.

```sh
python3 bench/tables.py kernel "$data/kernel-first.csv.gz" --cases
python3 "$data/report.py" "$data/wake.csv"
bash "$data/imported.sh"
```

### A local cursor for interleaved fields

A [second decoder trial](cursor) carried a local cursor through the
two-field loop. The parser still stored and loaded it twice per record.
On mixed-length input the patch reached 1.048× an unmodified rebuild
but just 1.008× the measured 3d7b081a binary. It lost all ten blocks
against 94a5e8b8. The patch stays disabled.

### Live allocations

The [owner test](held.py) holds the same batch through parsing and
mutable access. Both builds first parse and serialize the fixtures.
That warmup leaves a spare arena on the thread. The vector of owners
is preallocated before the first sample. Each owner takes another
64 bytes in the vector.

[All 40 samples](held.csv) agreed across two process launches each.
These are net live Rust heap bytes at [3d7b081a](https://github.com/mingley/pure-protobuf/commit/3d7b081a2875b8d0c5a945ed710df6961032a6d3)
and 94a5e8b8. A first check at [e5a0efe0](https://github.com/mingley/pure-protobuf/commit/e5a0efe0f3e77486c0b5c766d2d209f3beda98ac)
gave the same values. Each of the five tiny messages gave the same result.
Every delta returned to zero after dropping the messages. These
measurements exclude allocator overhead, resident pages and C arenas.

| Fixture | One parsed | One mutable | 128 parsed | 128 mutable |
| --- | ---: | ---: | ---: | ---: |
| Tiny, each | 0 | 0 | 0 | 36,576 |
| GoogleMessage1 proto2 | 528 | 1,776 | 67,584 | 263,904 |
| GoogleMessage1 proto3 | 512 | 1,760 | 65,536 | 261,856 |
| GoogleMessage2 | 928 | 4,344 | 118,784 | 592,608 |
| gRPC request | 176 | 1,551 | 22,528 | 235,104 |
| gRPC response | 120 | 216 | 15,360 | 64,224 |

## Active calls when the first offer fails

At 6,500 offers/s the [client](https://github.com/mingley/pure-protobuf/commit/8d143e42eecc06889c7a6dbcf983b0f4760135c4)
traced six blocks against a fixed 94a5e8b8 server. Each trial offered
10,240 requests for four replies, with 128 available permits. All
endpoints used Prost. The tracer records the first 32 offers and
[every rejection](admission.csv). At the first rejection in each run,
it follows all [128 permit holders](holders.csv) through release.

| Client → server | Rejected | Runs with a rejection | Before task start | Started, no first reply | After first reply |
| --- | ---: | ---: | ---: | ---: | ---: |
| pbrs → pbrs | 402 | 1/6 | 128 | 0 | 0 |
| pbrs → Tonic | 1,449 | 5/6 | 330 | 310 | 0 |
| Tonic → pbrs | 369 | 1/6 | 4 | 124 | 0 |
| Tonic → Tonic | 1,578 | 3/6 | 92 | 292 | 0 |
| pbrs → Tonic, 10 ms gaps | 4,462 | 1/1 | 0 | 0 | 128 |
| Tonic → Tonic, 10 ms gaps | 4,546 | 1/1 | 0 | 0 | 128 |

The last three columns count permit holders once per affected run.
No holder finished before the failed check or changed stages during
that check. Starting a task precedes polling its RPC future. The trace
does not identify whether a call had sent its request yet.

The four ordinary pairings lost 3,798 of 245,760 offers. Even the
scheduler with an immediately ready task lost 1,374 of 61,440. All 256
holders in the deliberately delayed controls had seen a reply. Tracing
adds synchronization, so use these timelines only for diagnosis. See
[the replay](../../benchmarks/running.md#grpc) for the untraced controls.

## Packed integers

The [trial](packed/window.patch) follows the boundary-mask approach in
[Vectorized VByte Decoding](https://arxiv.org/abs/1503.07387). It uses
up to four 16-byte masks to locate varint terminators. It leaves a
nine-byte tail for lookahead and checks that the tenth byte fits.
The [replay](packed/replay.sh) builds both the shipping and experimental
decoder at 94a5e8b8. Each uses the same harness and Prost 0.14.4.

[Fixed inputs](packed/packed.csv) and [shuffled inputs](packed/shuffled.csv)
cover 72 combinations of fixture and operation in eight blocks on CPU 3.
Separate allocation probes found matching counts and requested bytes
for the two pbrs builds in every case. The table shows full reads.
A ratio above 1× favors the experimental decoder.

| Input | Values | vs shipping | Wins | vs Prost |
| --- | ---: | ---: | ---: | ---: |
| Fixed `int32` | 8 | 0.98× | 1/8 | 0.76× |
| Fixed `int32` | 256 | 0.98× | 1/8 | 1.14× |
| Fixed `uint32` | 256 | 1.01× | 5/8 | 1.10× |
| Shuffled `int32` | 256 | 2.52× | 8/8 | 2.81× |
| Shuffled `uint32` | 256 | 2.74× | 8/8 | 2.39× |
| Shuffled wide | 256 | 2.31× | 8/8 | 2.23× |
| Shuffled `uint64` | 256 | 0.96× | 0/8 | 1.85× |

The trial stays disabled. Its test build passed the 500,000-input
differential campaign and the targeted Miri test. Keep the short
inputs and shuffled `uint64` controls when changing the dispatch.

## Bounded resource checks

The [server and client](https://github.com/mingley/pure-protobuf/commit/41c2c2a19764dc5e10869b199115161df9f9e970)
shared a two-worker process. All runs requested 30 seconds on Linux
with seed `20261002` and the original limits. The reader pauses for
60 ms, then expects 128 replies of 2 KiB through a 1 KiB stream window.
The server deadline remains 300 ms. A separate mixed campaign uses
a 3 s deadline, TLS, gzip, payloads through 1 MiB and injected faults.

Each row links to the raw report. Peaks are tracked bytes per endpoint.
The limits were 262,144 bytes for the paused reader and 8,388,608 for the
mixed profiles. The byte gauges exclude allocator overhead and socket
buffers. The Cargo profile and executable hash matched across the three runs
of each build.

| Test | Build | Elapsed s | Completed drains | Server peak | Client peak | Result |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| [Reader 1](reader/resource-debug-1.json.gz) | debug | 30.61 | 68 | 32,896 | 29 | passed |
| [Reader 2](reader/resource-debug-2.json.gz) | debug | 30.49 | 68 | 24,672 | 29 | passed |
| [Mixed](reader/mixed-debug.json.gz) | debug | 31.31 | 9 | 1,048,585 | 1,048,585 | passed |
| [Reader 1](reader/resource-release-1.json.gz) | release | 30.38 | 72 | 20,560 | 29 | passed |
| [Reader 2](reader/resource-release-2.json.gz) | release | 30.55 | 72 | 20,560 | 29 | passed |
| [Mixed](reader/mixed-release.json.gz) | release | 33.22 | 10 | 1,048,585 | 1,048,585 | passed |

Every recorded drain had zero active observed calls, byte charges and
permit tokens. These short runs do not establish sustained performance.
See [limits and replay](../../resource-budgets.md#http2-resource-checks).
After decompressing a report, use `--validate <report.json>` with the
matching runner. A failed run must fail validation.

## Retry and serving regressions

At 41c2c2a1 the first retry run passed 19 of 21 tests. Both failures
reproduced at 94a5e8b8. A stalled uploader received either ordinary
response headers or HTTP 503 with `grpc-status: 0`, followed by a peer
`RST_STREAM(CANCEL)`. The tests expected `UNAVAILABLE`. The sender
[reports the reset](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md#errors)
as `CANCELLED`. The initial zero status cannot complete the upload.
An HTTP 503 without gRPC status and an explicit `RESOURCE_EXHAUSTED`
still take precedence over that reset. Both retain the response metadata.

[787e3240](https://github.com/mingley/pure-protobuf/commit/787e3240d2f4ea58e22a4d720f9e08c8d6d19981)
changes the assertions and documentation only. It checks that a transport
cause distinguishes peer resets from caller cancellation. Committed
responses followed by `CANCEL` and `REFUSED_STREAM` have distinct codes.
Both preclude policy and transparent retries. The tests check resource
release and a successful follow-up on both request shapes.
[Retry matrix](../../retry-contract.md#6-retry-regression-tests)

The first serving run passed 1,083 of 1,085 tests. One check omitted
the module that documents response compression. The other found a missing
link to the connection lifetime controls. The rerun covers both.

```sh
cargo test --locked -p pbrs-grpc --test retry_safety --test serving \
  --test early_upload_response --test closed_upload_precedence --test rpc \
  -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --all-features --test retry_safety \
  --test serving -- -D warnings
RUSTDOCFLAGS="-D rustdoc::broken_intra_doc_links" cargo doc --locked \
  -p pbrs-grpc --lib --all-features --no-deps
```

All reruns passed. Counts were 21 retry, 1,085 serving, 13 early response,
two closed upload and 12 RPC tests. Clippy and rustdoc passed too.

An independent run at 41c2c2a1 passed 1,814 tests in 20 binaries,
including 1,057 gRPC library tests and 89 retry policy tests. Its two
ignored resource tests ran separately under the limits above. The
[interoperability results](../../status.md#grpc-interoperability)
list supported and unsupported combinations.
