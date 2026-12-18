# Benchmark index

[Current measurements](benchmarks/README.md) · [Run locally](benchmarks/running.md) · [Qualification rules](benchmark-contract.md)

The current tables identify their dated source, peer versions and raw captures.
Compare matching rows. A codec microbenchmark measures different work from
a gRPC round trip.

| Question | Start here |
| --- | --- |
| How much does a generated message cost? | [Generated Rust](benchmarks/README.md#generated-rust) |
| What happens with Google's bindings? | [Wire kernel](benchmarks/README.md#google-wire-kernel) |
| How do the transports compare with one codec? | [gRPC](benchmarks/README.md#grpc-with-the-same-codec) |
| What needs more work? | [Open comparisons](gap-audit.md) |

## Historical results

Use the [archive](benchmarks-history.md) for studies predating the current tables.
The full reports include small inputs, losses and rejected experiments.

<a id="protobuf-and-code-generation"></a>
<a id="when-does-a-packed-field-keep-the-input"></a>
- [Packed field ownership and code generation](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#protobuf-and-code-generation)
<a id="latest-runtime-and-generator-results-october-27"></a>
<a id="typed-map-iteration-october-27"></a>
- [Earlier runtime and map experiments](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks.md#older-direct-links)
