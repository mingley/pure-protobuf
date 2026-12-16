# Benchmarks

[**Performance at a glance**](../docs/benchmarks/README.md) · [Reproduce the measurements](../docs/benchmarks/running.md) · [All studies](../docs/benchmarks.md)

| Compare | Results |
| --- | --- |
| Rust bindings vs Prost | [Encode, decode, read and build](../docs/benchmarks/README.md#generated-rust) |
| gRPC client and server vs Tonic | [Throughput, p50, p99, CPU and allocations](../docs/benchmarks/README.md#grpc-with-the-same-codec) |
| Google-generated messages vs C upb | [Packed writes](../docs/benchmarks/README.md#google-wire-kernel) |
| Dynamic messages vs prost-reflect | [JSON reads](../docs/benchmarks/README.md#reflection) |
| SX workloads | [Codec, server and client tables](../docs/benchmarks/README.md#sx-workloads) · [Run locally](sx/README.md) |
