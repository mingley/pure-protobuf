# Benchmark index

[Current measurements](benchmarks/README.md) · [Run locally](benchmarks/running.md) · [Qualification rules](benchmark-contract.md)

The current tables identify their dated source, peer versions and raw captures.
Compare all nine endpoint pairs with [Prost](evidence/scheduling-20261219/readers/prost.md)
and [generated pbrs](evidence/scheduling-20261219/readers/pbrs.md).
The [eight-upload repeat](evidence/scheduling-20261219/readers/uploads.md)
keeps both fixed peers and uses 65,536 calls per sample.
The [worker comparison](evidence/scheduling-20261219/readers/workers/)
repeats one unchanged client to measure variation against a Tonic server.
The [longer native runs](evidence/scheduling-20261219/endpoints/long.csv)
cover an earlier transport revision. The [codec and kernel
tables](evidence/upload-20261219/cases.md) measure in-process operations.

| Question | Start here |
| --- | --- |
| How much does a generated message cost? | [Generated Rust](benchmarks/README.md#generated-rust) · [Packed integers](evidence/packed-windows-20261231/) · [Strings, bytes, nesting and records](evidence/native-records-20261231/) |
| How do verified field reads compare with C upb? | [Tiny RPCs and Google messages](evidence/kernel-short-owners/lookup/) · [Isolated varint](evidence/kernel-short-owners/scalar/) |
| What happens with Google's bindings? | [Wire kernel](benchmarks/README.md#google-wire-kernel) · [Editing parsed messages](evidence/kernel-children-20261231/) · [Clones after edits](evidence/kernel-short-owners/) · [Sparse replacements](evidence/kernel-short-owners/sparse/owned/) · [Allocator replay](evidence/kernel-short-owners/allocator/) · [Promotion and pages](benchmarks/README.md#repeated-byte-edits) |
| How do the transports compare with one codec? | [gRPC](benchmarks/README.md#grpc-with-the-same-codec) |
| Do more connections help both endpoints? | [One versus four](evidence/scheduling-20261219/connections.md) · [Equal counts against Tonic](evidence/scheduling-20261219/pool-peers.md) |
| How does a blocked request scale with the queue? | [Arrival order](evidence/slot-order-20261231/) · [Admission timings](evidence/scheduling-20261219/admission-queue/indexed/) · [Waiting for a stream ID](evidence/scheduling-20261219/readers/overtakes/) · [Last available slot](evidence/scheduling-20261219/readers/challenge/) · [FIFO submission test](evidence/scheduling-20261219/readers/submission/) · [One fixed Tonic server](benchmarks/README.md#two-replies-from-a-fixed-tonic-server) |
| How does the final status affect native calls? | [Fixed Tonic client](evidence/status-trailers-20261222/#native-server) · [All ten cases](evidence/status-trailers-20261222/cases.md) |
| Why can short streaming calls fail under load? | [Queued DATA](evidence/server-readers-20261222/) · [Two fixed clients](evidence/server-readers-20261222/budgets.md) · [Four experiments](evidence/server-readers-20261222/cases.md) |
| How much does a Web trailer frame allocate? | [Encoder checks](evidence/status-trailers-20261222/) · [All 15 inputs](evidence/status-trailers-20261222/allocations.csv) |
| How much does safe response registration cost? | [Fixed Tonic server](evidence/registration-20261220/) · [All cases](evidence/registration-20261220/cases.md) |
| Where do scheduled offers stall? | [Offered load](benchmarks/README.md#scheduled-calls) · [Dispatcher and idle clock](evidence/scheduling-20261219/dispatcher/) |
| How much does the client reassemble? | [HTTP/2 DATA](benchmarks/README.md#http2-data-fragmentation) · [Read buffer growth](evidence/scheduling-20261219/rollover/) |
| What needs more work? | [Open comparisons](gap-audit.md) |

## Historical results

The [earlier December 19 study](evidence/upload-20261219) includes client
worker counts and scheduled admission. The [previous comparison](evidence/kernel-rpc-20261219) includes longer uploads
and large replies with fixed peers. The [handoff replay](evidence/recovered-comparison-20261219) includes
the rejected whole-write experiment and its longer follow-up.
Use the [archive](benchmarks-history.md) for studies predating the current tables.
The full reports include small inputs, losses and rejected experiments.

<a id="protobuf-and-code-generation"></a>
<a id="when-does-a-packed-field-keep-the-input"></a>
- [Packed field ownership and code generation](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#protobuf-and-code-generation)
<a id="latest-runtime-and-generator-results-october-27"></a>
<a id="typed-map-iteration-october-27"></a>
- [Earlier runtime and map experiments](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#older-direct-links)
