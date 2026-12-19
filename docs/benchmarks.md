# Benchmark index

[Current measurements](benchmarks/README.md) · [Run locally](benchmarks/running.md) · [Qualification rules](benchmark-contract.md)

The current tables identify their dated source, peer versions and raw captures.
Use the [December 19 samples](evidence/upload-20261219) and
[per-case tables](benchmarks/running.md#inspect-the-published-data) to compare matching rows. A codec microbenchmark measures different work from
a gRPC round trip.

| Question | Start here |
| --- | --- |
| How much does a generated message cost? | [Generated Rust](benchmarks/README.md#generated-rust) |
| What happens with Google's bindings? | [Wire kernel](benchmarks/README.md#google-wire-kernel) |
| How do the transports compare with one codec? | [gRPC](benchmarks/README.md#grpc-with-the-same-codec) |
| Where do scheduled offers stall? | [Offered load](benchmarks/README.md#scheduled-calls) |
| How much does the client reassemble? | [HTTP/2 DATA](benchmarks/README.md#http2-data-fragmentation) |
| What needs more work? | [Open comparisons](gap-audit.md) |

## Historical results

The [previous comparison](evidence/kernel-rpc-20261219) includes longer uploads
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
