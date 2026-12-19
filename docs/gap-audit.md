# Open performance and compatibility checks

## December 19, 2026

The [benchmark tables](benchmarks/README.md) include before and after results,
cross-implementation comparisons, raw data and [replay commands](benchmarks/running.md).
The [replay](benchmarks/running.md) pins separate source revisions for each comparison.

| Change | Finding | Remaining work |
| --- | --- | --- |
| [Generated children and packed integers](https://github.com/mingley/pure-protobuf/commit/2b9af70cb630f925724a23338a299650792cabd7) | [Allocation checks](../tests/repeated_storage.rs) include mixed widths and later appends. | Measure changing inputs, reads and edits separately. |
| [Packed varints](https://github.com/mingley/pure-protobuf/commit/7e0375416b77fd087c695393e01f34b1d2864144) | [Shuffled](evidence/recovered-comparison-20261219/shuffled.csv) 32-bit unsigned and ZigZag round trips improved in six of six blocks. | Improve short and wide reads. Check scalar tails, partial errors and allocation counts alongside throughput. |
| [JSON descriptors](https://github.com/mingley/pure-protobuf/commit/8839499043301a5fe78a16e5a124dad8442b4af3) | [Nested ownership tests](../tests/json_nested_descriptors.rs) cover independently retained children. | Repeat escaped-name checks with both object orderings before claiming a speedup. |
| [Kernel storage](https://github.com/mingley/pure-protobuf/commit/8839b7a0fcff8fdc6d595a5d965b15bb34425581) | [Fixed-size interleaved records](benchmarks/README.md#google-wire-kernel) now reuse canonical headers. The 1,024-pair case used four fewer allocation requests. | Measure retained storage after edits, fusion and donor drop. Mutable access and small edits still need work. |
| [Kernel clones](upb.md) | Cloning 1,024 distinct eight-byte strings used [zero new allocations](evidence/recovered-comparison-20261219/kernel-alloc.csv). A first edit required five, including parse. | Measure how long shared data stays live across repeated replacements. C upb FASTTABLE still wins 20 of 22 standalone scans. |
| [HTTP/2 admission](https://github.com/mingley/pure-protobuf/commit/51195f6bc9f89a65cef46977403b021110c4ce53) | [Waiting for queue space](benchmarks/README.md#http2-data-fragmentation) cut reassembly by 98.9% on 64 × 128 KiB replies. The [long repeat](evidence/recovered-comparison-20261219/edge-fixed.csv) lost 12–15% throughput, so the change stays out. | Profile socket writes, credit stalls and server CPU with one fixed peer. |
| [Client and server](https://github.com/mingley/pure-protobuf/commit/8839b7a0fcff8fdc6d595a5d965b15bb34425581) | [Mixed endpoint runs](benchmarks/README.md#grpc-with-the-same-codec) keep the Tonic client or server fixed. Every [overload run](evidence/recovered-comparison-20261219/overload.csv) dropped offers before dispatch. | Repeat on dedicated cores. Include queue delay, time to first reply, CPU and failed offers. |
| [Blocked senders](https://github.com/mingley/pure-protobuf/commit/ca5ead46a00bee61299a662e9d8eaa595d788277) | A remote reset now propagates its cause through the capacity wait. The clean-close, preclosed upload and [resource tests](evidence/recovered-comparison-20261219/README.md#resource-checks) passed. | Repeat slow readers and small peer windows under sustained load. Monitor earlier scheduling misses. |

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
