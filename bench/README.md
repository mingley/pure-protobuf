# Benchmark tools

The code that times pbrs against its peers. To see the results, start with
[results at a glance](../docs/benchmarks/README.md). To run them, follow
[run the benchmarks](../docs/benchmarks/running.md).

| Compare | Code | Results |
| --- | --- | --- |
| Generated messages with Prost and C upb | [Codec driver](../tests/proof/codec_benchmark/README.md) | [Messages](../docs/benchmarks/protobuf.md) |
| Google's Rust API on pbrs and on C upb | [`kernel.sh`](kernel.sh) and [`kernel/`](kernel/) | [Google kernel](../docs/benchmarks/google-kernel.md) |
| gRPC clients and servers with Tonic | [`rpc.py`](rpc.py) and [rpc-bench](../rpc-bench/README.md) | [gRPC](../docs/benchmarks/grpc.md) |
| Dynamic messages with prost-reflect | Earlier revisions | [Reflection](../docs/benchmarks/protobuf.md#reflection) |
| SX workloads | [`sx/`](sx/README.md) | [Earlier tables](../docs/benchmarks/grpc.md#sx-workloads) |

[`tables.py`](tables.py) checks raw samples and prints full tables.
[`charts.py`](../docs/benchmarks/charts.py) draws the published charts.

The [peer crates](peers/) build independent bindings with Prost, Buffa and
Google's Rust generator. [Parsing probes](probes/Cargo.toml) share one schema
and timing loop. Their [original measurements](../docs/inventory/README.md)
describe earlier versions.

## Next steps

- [Find a result by question](../docs/benchmarks.md)
- [Rules for a qualified performance claim](../docs/benchmark-contract.md)
