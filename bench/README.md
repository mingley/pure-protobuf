# Benchmarks

[**Performance at a glance**](../docs/benchmarks/README.md) · [Reproduce the measurements](../docs/benchmarks/running.md) · [All studies](../docs/benchmarks.md)

| Compare | Results |
| --- | --- |
| Rust bindings vs Prost | [Parse, read and re-encode](../docs/benchmarks/README.md#generated-rust) |
| gRPC client and server vs Tonic | [Throughput, p50, p99, CPU and allocations](../docs/benchmarks/README.md#grpc-with-the-same-codec) |
| Google-generated messages vs C upb | [Parse and clone repeated bytes](../docs/benchmarks/README.md#google-wire-kernel) |
| Dynamic messages vs prost-reflect | [Previous JSON reads](../docs/benchmarks/README.md#reflection) |
| SX workloads | [Previous codec, server and client tables](../docs/benchmarks/README.md#sx-workloads) · [Run locally](sx/README.md) |

The [peer crates](peers/) build independent bindings with Prost, Buffa and
Google's Rust generator. [Parsing probes](probes/Cargo.toml) share one schema
and timing loop. Their [original measurements](../docs/inventory/README.md)
describe earlier versions.
