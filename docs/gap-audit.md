# Open performance and compatibility checks

## December 19, 2026

The [benchmark tables](benchmarks/README.md) include before and after results,
cross-implementation comparisons, raw data and [replay commands](benchmarks/running.md).
Run the scripts from [`c69e70887`](https://github.com/mingley/pure-protobuf/commit/c69e7088776fea73af1dbc3b97a31aeaf91b31ac) or a later checkout.

| Change | Finding | Remaining work |
| --- | --- | --- |
| [Generated children and packed integers](https://github.com/mingley/pure-protobuf/commit/2b9af70cb630f925724a23338a299650792cabd7) | [Allocation checks](../tests/repeated_storage.rs) include mixed widths and later appends. | Measure changing inputs, reads and edits separately. |
| [Packed varints](https://github.com/mingley/pure-protobuf/commit/c7134a345fe436be5b1ca1f0e2f9b6fa2fe14e53) | Unedited round trips avoid decoding and re-encoding. Parse alone took 6–11 ns longer on the three new cases. | Profile the read path and code layout. A second word scan helped `sint32` writes but lost ground on read controls and was left out. |
| [JSON descriptors](https://github.com/mingley/pure-protobuf/commit/8839499043301a5fe78a16e5a124dad8442b4af3) | [Nested ownership tests](../tests/json_nested_descriptors.rs) cover independently retained children. | Repeat escaped-name checks with both object orderings before claiming a speedup. |
| [Kernel storage](https://github.com/mingley/pure-protobuf/commit/e987eb51b87e89e34b3ab24f406a4c728de8e7e6) | [Verified messages](upb.md) passed 17 generated consumer tests with each of protoc 35.1 and 36.1 using the [updated driver](../bench/kernel.sh). | Compare a full read, first edit and retained heap against both C upb decoders. |
| [Kernel clones](https://github.com/mingley/pure-protobuf/commit/adc77e87ae8b822e8b52f83f101ad5fe51e61fa0) | A matching clone needs six requests. The [owner checks](../src/runtime/decode.rs) passed strict-provenance Miri. | Reduce parse allocations for distinct values. C upb still wins on short arrays. |
| [HTTP/2 admission](https://github.com/mingley/pure-protobuf/commit/dcaa5d856) | [Client and server requests](decisions/grpc-execution.md) keep their fields across worker changes. All 1,002 gRPC library tests passed with `cargo test --locked -p pbrs-grpc --lib`. | Repeat short and long streams with a fixed peer. Check p99, early cancellation and buffers under load. |
| [Server responses](https://github.com/mingley/pure-protobuf/commit/91b012c87b7bd2753be5500c5a8489869f1cff25) | One response path covers all four call shapes. Two and eight replies use fewer requested bytes. | Investigate long streams, mixed-size batches and the cost of the first reply under a common offered rate. |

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
| HTTP/2 · RX-13 | [Replay the stream copy counts](../HANDOFF.md) and compare buffer growth at a common offered rate | Retain TLS, plaintext and overload controls. Reject latency regressions even if allocations fall. |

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
