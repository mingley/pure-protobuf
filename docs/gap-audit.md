# Open performance and compatibility checks

## December 19, 2026

The [benchmark tables](benchmarks/README.md) include before and after results,
cross-implementation comparisons, raw data and [replay commands](benchmarks/running.md).

| Change | Finding | Remaining work |
| --- | --- | --- |
| [Verified string ranges](evidence/scheduling-20261219/README.md#changes-in-the-runtime) | At 898d7c01 a stale extension at the exclusive end of a range no longer activates UTF-8 validation. A failed registration leaves earlier tags untouched. | Bind generated modules and descriptors to the same schema revision. A coherent but stale descriptor set is still ambiguous. |
| [Extension collisions](evidence/scheduling-20261219/extensions/conflicts/) | e72a21e8 rejects duplicate extension names and host/tag collisions before publishing a descriptor pool. All five v35.1 conformance results matched 94f949e9. | Check repeated imports with different source information and conflicts across independent pools. |
| [Inline integer cache](evidence/scheduling-20261219/packed/cache/) | Reusing the 104-byte field allocation removed the extra request. The trial slowed 15/24 full reads and both singleton controls lost every block. | Keep disabled. Measure dispatch and initialization before changing the cache size. |
| [Direct packed reads](evidence/scheduling-20261219/packed/view) | Eight-value 32-bit reads beat Prost 1.13–1.27× on a single visit. Eight visits took 1.61–2.10× the original time. Both singleton controls slowed in all eight blocks. | Keep disabled. Test retaining the decoded run without growing the field or making the first edit allocate twice. |
| [Reusing reserved space](evidence/scheduling-20261219/packed/reserved/) | Shuffled eight-value reads improved 1.22× and 1.32× without an allocation change. Both still lost to Prost and fixed 256-value `int32` slowed in every block. | Keep disabled. [Removing synchronization](evidence/scheduling-20261219/packed/publication/) alone saved just 0.05 ns on fixed `uint32` with fat LTO. Measure construction and validation separately. |
| [Short packed reads](evidence/scheduling-20261219/packed) | The 32-bit decoder gained 1.08–1.39× on four small reads but trailed Prost in all four. Two 256-value controls slowed. An edited vector reallocated sooner. | Keep disabled. Check the cost of reserving space separately, match both peers across link layouts and include nonempty edits. |
| [Packed reads](benchmarks/README.md#generated-rust) | The [64-byte trial](evidence/upload-20261219/packed) sped up shuffled `uint32` reads 2.74×. Fixed `int32` reads and shuffled `uint64` slowed. It stays disabled. | Keep mixed runs out of the short and narrow paths. Check signed, wide, overlong and malformed tails. |
| [Extension checks](status.md#protobuf-compatibility) | The [host check](evidence/scheduling-20261219/hosts.py) rejects missing and duplicate declarations before writing. Both registered modes pass all 2,835 binary cases. | [Both loaders](evidence/scheduling-20261219/extensions/imports/) now reject ambiguous types. Test stale schemas across independent pools. Unregistered string extension 133 still fails the recommended case. |
| [Google kernel](benchmarks/README.md#google-wire-kernel) | [3d7b081a](https://github.com/mingley/pure-protobuf/commit/3d7b081a2875b8d0c5a945ed710df6961032a6d3) beat Before in 17 of 22 scans and FASTTABLE in 15. Scanning 16 labels gained 20% over Before. | Empty, short and long scans lost ground. The [local cursor trial](evidence/upload-20261219/cursor) still lost all ten mixed-length parses to 94a5e8b8. Isolate long-length fallback and short UTF-8 checks. |
| [Byte ownership](evidence/scheduling-20261219/README.md#panicking-byte-owners) | Strict Miri found a leak when the last external owner panicked after a copy. Both the 3-byte arena case and a 37-byte alias case pass on 0fd7e2d4. | Exercise unwind through other ownership conversions and generated edits. |
| [Inline frame layout](evidence/scheduling-20261219/scans/README.md#full-kernel-comparison) | Empty scans improved 1.47×. All ten mixed record clones slowed and 31 of 280 operations fell below 0.95× the previous build. | Keep disabled. Move absence handling to parse time and retest clone and mutable access. |
| [Empty field marker](evidence/scheduling-20261219/scans/README.md#empty-field-marker) | Recording absence during verification improved empty scans 1.49×. Interleaved parse and first edit lost all ten blocks. | Keep disabled. Compare generated getter cost with direct FASTTABLE access on small and mixed inputs. |
| [Byte transfer](evidence/scheduling-20261219/mutable/transfer/) | A unique 64 KiB edit improved 1.985×, while an eight-byte slice reached 0.530×. The empty header alone improved 17/18 first edits but lost twice on alternating values. | Keep both disabled. Test an exact-size transfer before trimming retained spare capacity. |
| [First edits](evidence/scheduling-20261219/mutable/README.md#full-comparison) | Combining an empty header, private slot initialization and direct materialization improved 16 of 18 edits. Tiny request clone and view fell to 0.873×. | Keep disabled. Isolate the cost of transferring an owned replacement buffer and keep the nonempty controls. |
| [Verified byte runs](evidence/scheduling-20261219/mutable/window/) | Sharing short repeated strings cut GM2 editable parse requests from 30 to 24 and gained 4%. FASTTABLE remained 3.6× faster. Request and response clones slowed in both builds. | Both trials remain disabled. Address slot and node costs without growing the verified clone path. |
| [Editable messages](evidence/upload-20261219/README.md#materializing-a-verified-message) | Nine of ten mutable parses improved. [Live allocations](evidence/upload-20261219/held.csv) matched Before. Typical GoogleMessage2 reached 0.27× FASTTABLE with 30 allocation requests. | Reduce allocations in the editable representation. Check mutation after clone, donor drop, merge and fusion. FASTTABLE still won all ten. |
| [Endpoint timings](benchmarks/README.md#grpc-with-the-same-codec) | At 445189af both pairs led by paired median on 9/9 workloads. Generated ping-pong split 3/6. Fixed peers exposed five Prost losses and one with generated pbrs. [Longer runs](evidence/scheduling-20261219/endpoints/long.csv) reversed ping-pong and 128 replies. | Repeat the 0.910× Prost ping-pong server and 128-reply client on independent hardware. Explain upload and streaming regressions against d8cc6f77. |
| [Client CPU](evidence/upload-20261219/cpu) | [fa3a8e87](https://github.com/mingley/pure-protobuf/commit/fa3a8e87390d1a8848004647cab6b3d2b35e63fa) varied client workers with a fixed server. One worker cut voluntary switches by 99% for unary and eight uploads but lost throughput in all three long streams. [Worker checks](../bench/tables.py) exclude asymmetric settings from the main table. | Trace stream handoffs and waits under one and two workers. Test independent connection ownership under concurrent calls. Retain long-stream and identical-binary controls. |
| [One versus four connections](evidence/scheduling-20261219/connections.md) | At 41c2c2a1 the native pair improved on eight of nine workloads, but lost 16.9% on the pipeline. With four connections 128 uploads and replies [trailed Tonic](evidence/scheduling-20261219/pool-peers.md). | Repeat on the current transport and trace per-socket work. Separate connection ownership from task scheduling. |
| [Client sender and pool selection](evidence/scheduling-20261219/README.md#sharing-sender-ownership) | Sharing a sender regressed five of 18 cases. The faster isolated picker lost nine of 18, including long uploads with both peers. | Keep both disabled. Trace lock hold time and wakeups on long uploads under a fixed peer. |
| [Scheduled calls](benchmarks/README.md#scheduled-calls) | 11,205 missed dispatches in 829,440 offers. Every complete run exceeded the lag limit. At the first rejection in [traced runs](evidence/upload-20261219/holders.csv) 554 holders had no task start and 726 awaited a first reply. | Separate the first request write from the rest of each call. Repeat with independent scheduling and isolated cores. |
| [Independent dispatch](evidence/scheduling-20261219/pacing) | Moving the first poll to a separate thread cut median lag in 32/32 RPC comparisons. No complete run passed the 10% screen. Client CPU rose 46% across 15 complete pairs and misses rose from 1,006 to 1,125. | Keep disabled. Isolate request submission from handoff and measure actual first write before attributing latency to the transport. |
| [Linux timerfd](evidence/upload-20261219/timer) | Misses fell from 852 to 24 per 156,000 ordinary offers. Median client CPU rose 96% in complete pairs. All complete runs failed the 10% lag limit. | Keep disabled. Separate offer generation from the client runtime and include a ready-task control. |
| [Slow readers](evidence/scheduling-20261219/README.md#slow-readers) | After 297 debug and release cycles at 7d65afde, 215 reader and 28 mixed cycles drained at 445189af. All 307 drains on 3678399d released tracked calls, bytes and permits. | Explain the earlier 300 ms timeouts and complete the 24-hour test. |
| [Retry commitment](retry-contract.md#6-retry-regression-tests) | [787e3240](https://github.com/mingley/pure-protobuf/commit/787e3240d2f4ea58e22a4d720f9e08c8d6d19981) checks peer `CANCEL` and `REFUSED_STREAM` during stalled uploads after response headers. Neither caused a replay. | Repeat committed resets with independent HTTP/2 peers. |
| [Receive credit](evidence/scheduling-20261219/README.md#http2-regression-checks) | Seven retirement and credit paths now release the engine lock before waking the driver. Wire checks count connection and stream updates separately. | Exercise receive-window changes with many simultaneous readers. |
| [Paused uploads and senders](evidence/scheduling-20261219/README.md#returning-credit-and-waking-blocked-senders) | DATA and SETTINGS now release previously withheld stream credit. At e856e09a all five connection transitions and five stream endings notify admission waiters after unlocking. | Compare CPU under a saturated stream limit. |
| [Blocked request queue](evidence/scheduling-20261219/admission-queue/) | At 86be246f a repoll with 1,024 waiters took 28.8 ns instead of 923.9 ns. One-waiter bursts lost about 1% in both builds. | Filling the queue still scales quadratically. Canceled weak slots can survive until the next insertion or drain. Measure time to admission during sustained overload. |
| [Stream task notifications](evidence/scheduling-20261219/README.md#stream-task-notifications) | At b2751ec2 all seven synchronous wake probes observed both locks released, including twelve pending responses at EOF. | Five replacement checks passed at 1491766c and two admission cases passed at f5511a9b. The [saturated repoll](evidence/scheduling-20261219/admission-queue/) now takes constant time. [Clean retirement](evidence/scheduling-20261219/README.md#releasing-tasks-on-clean-stream-retirement) now releases all three stale handles outside both locks. Measure pressure on the overflow vector. |
| [Cancellation while sizing](evidence/scheduling-20261219/README.md#sizing-and-application-failures) | At 5a7cedff and c0de9bf3 the 96 upload checks and eight single-request cases passed. A selected user error keeps its status and metadata. | Check independently scheduled bidi failures, slow codecs and observers under load. Synchronous callbacks cannot be interrupted. |
| [Remote resets](../pbrs-grpc/tests/server_stream_reset.rs) | Peer cancellation during blocked output and a reset between writes each reach observers once. A sibling survives overload, both resets and a deadline on the same connection. | Repeat with independent network peers under sustained load. |
| [Request admission](evidence/upload-20261219/README.md#waking-the-http2-driver) | The client releases both HTTP/2 locks before calling the waker. Swapping only the unchanged server moved a median by 18.3%. | Keep the reentry tests. Recheck contention on dedicated cores before attributing throughput changes. |
| [Queued cancellations](../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs) | Removing queued DATA lets the reset follow the opening headers even at zero credit. [Writer counters](evidence/kernel-rpc-20261219/send-counts.txt) show fewer capacity checks. | Exercise queue pressure with simultaneous streams. Observe contention separately from method counts. |
| [Receive storage](../pbrs-grpc/src/h2_backend/codec/framed_read.rs) | Growth can hide an earlier prefix. A 600/200/700 KiB sequence now releases oversized backing on idle. A 512/200/700 KiB sequence reuses it. | Measure live memory with held replies and the cost of conservative discards. |
| [Rejoining an intact prefix](evidence/scheduling-20261219/intact/repeat/) | At b299e3c2 the 8f99002b gains reversed. All four 128 KiB comparisons lost despite 78–86% less reassembly. Smaller payloads helped only with the native client. | Keep disabled. Check server write counts, CPU and first-response delay on the same connections. |
| [Split replies](evidence/scheduling-20261219/rejoin) | In 36 fixed-client cells an intact two-part prefix could explain about 52% of reassembly on zeros and 51% on verified noise. Empty queues and longer fragment chains account for the rest. | Measure the cost of receiving multiple slices directly, including retained bytes and small messages. |
| [HTTP/2 admission](https://github.com/mingley/pure-protobuf/commit/51195f6bc9f89a65cef46977403b021110c4ce53) | [Waiting for queue space](benchmarks/README.md#http2-data-fragmentation) cut reassembly by 98.9% on 64 × 128 KiB replies. The [long repeat](evidence/recovered-comparison-20261219/edge-fixed.csv) lost 12–15% throughput, so the change stays out. | Profile socket writes, credit stalls and server CPU with one fixed peer. |

## Start the next task

Use the [current table](benchmarks/README.md) and [work queue](../TODO.md).
Reproduce one result with the same inputs before changing the implementation.
Only close a comparison when the public path passes its controls.

| Area | Next comparison | Checks to keep |
| --- | --- | --- |
| Google kernel · UK-07ai | Short byte strings with distinct values, repeats and occasional empties | Replace a slot, drop the donor, fuse arenas and clone again. Measure parse, clone, clear and retained memory. |
| Generated Rust · PK-14 | Packed integers and fixed-width fields on slices and shared input | Canonical and overlong encodings, full reads, split fields, edits and large backing allocations |
| Reflection · PK-16e | Escaped and ordinary JSON names, repeated scalars and maps | Duplicate names, ignored fields and errors in nested objects |
| Map parity · PK-30 | Compare encoded defaults before counting adoption RPCs | [Wire differences](decisions/map-entry-wire-parity.md) and reads by both implementations |

## gRPC client and server

| Area | Next comparison | Checks to keep |
| --- | --- | --- |
| Server · SV-09 and RX-10 | Four replies with a fixed client, then vary the stream length | Measure time to first reply and completion, server CPU and allocated bytes. Keep slow readers and cancellation tests. |
| Client · CL-09p | Deadline behavior on isolated cores with a fixed server | Separate generator lag, client scheduling and decode. Count rejected and unfinished offers. |
| HTTP/2 · RX-13 | Measure small echoes and the cost of holding the previous frame across a read | Keep fragmented headers, zero credit, TLS and overload controls. Track allocations separately from copied bytes. |

## Compatibility and release

- The [unregistered binary testee](upb.md#protobuf-conformance-by-rust-backend)
  still accepts invalid UTF-8 in extension 133. Keep registration and
  cross-extendee checks when changing the Google Rust kernel.
- Both clients passed the [grpc-go retry comparison](../tests/interop/README.md#retry-replay-and-throttling)
  in seven calls and nine attempts each. Extend the plaintext upload test
  to concurrent outages, TLS and cancellation during backoff.
- Reproduce the [paused-reader timeouts](resource-budgets.md#http2-resource-checks)
  on a dedicated host. Measure scheduler delays and HTTP/2 window updates
  with the same 300 ms deadline.
- Complete [sustained resource testing](resource-campaign.md) before extending
  [deployment claims](release-readiness.md). Compare both endpoints on
  independent hosts under the [same limits](benchmark-contract.md).

[Detailed December 17 investigation](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/gap-audit.md)
