# Open performance and compatibility checks

## December 19, 2026

The [benchmark tables](benchmarks/README.md) include before and after results,
cross-implementation comparisons, raw data and [replay commands](benchmarks/running.md).

| Change | Finding | Remaining work |
| --- | --- | --- |
| [Packed reads](benchmarks/README.md#generated-rust) | The [64-byte trial](evidence/upload-20261219/packed) sped up shuffled `uint32` reads 2.74×. Fixed `int32` reads and shuffled `uint64` slowed. It stays disabled. | Keep mixed runs out of the short and narrow paths. Check signed, wide, overlong and malformed tails. |
| [Extension checks](status.md#protobuf-compatibility) | The embedded and build-time profiles pass all 2,835 binary cases. The [cross-crate check](evidence/upload-20261219/imported.sh) binds only the registered type. | Compare encoded contents across more descriptors. Unregistered string extension 133 still fails the recommended case. |
| [Google kernel](benchmarks/README.md#google-wire-kernel) | [8f51a5d4](https://github.com/mingley/pure-protobuf/commit/8f51a5d4c3ad061fe711199973c7bf81b60507b6) won 19 of 22 scans against Before and 10 against FASTTABLE. Interleaved parses improved in every block. | Investigate the loss on 16 labels and the 13 first edits that trailed Before. Repeat across builds and architectures. |
| [Editable messages](evidence/kernel-rpc-20261219/kernel.csv.gz) | Mutable access to the small GoogleMessage2 fixture improved 1.25× but still ran at 0.58× FASTTABLE. | Profile slot initialization on typical mixed records and short gRPC responses. Keep donor drop, merge and fusion checks. |
| [Endpoint timings](benchmarks/README.md#grpc-with-the-same-codec) | On [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a), the native pairs each beat Tonic in nine cases and Before in four. | With both endpoints changed, eight uploads lost 15.4% and client CPU rose 25.3% in a [longer run](evidence/kernel-rpc-20261219/factorial.csv). Profile the client against a fixed server on dedicated cores. |
| [Scheduled calls](evidence/kernel-rpc-20261219/admission.csv) | Of 549 drops, 377 occurred on native → Tonic after all permits recorded a task start. Controls dropped 316 offers without an RPC. | At the first missed offer, correlate the 128 active calls with request writes, first replies and permit release. |
| [Queued cancellations](../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs) | Removing queued DATA lets the reset follow the opening headers even at zero credit. [Writer counters](evidence/kernel-rpc-20261219/send-counts.txt) show fewer capacity checks. | Exercise queue pressure with simultaneous streams. Observe contention separately from method counts. |
| [Receive storage](../pbrs-grpc/src/h2_backend/codec/framed_read.rs) | Growth can hide an earlier prefix. A 600/200/700 KiB sequence now releases oversized backing on idle. A 512/200/700 KiB sequence reuses it. | Measure live memory with held replies and the cost of conservative discards. |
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
