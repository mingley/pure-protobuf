# Documentation

[**Performance at a glance**](benchmarks/README.md) · [Detailed benchmarks](benchmarks.md) · [Run the benchmarks](benchmarks/running.md) · [Check feature parity](parity.md)

To try the native Rust gRPC client and server, install `protoc` and run
`cargo run -p pbrs-grpc-example-greeter` from the repository root. The greeter
exercises unary, client-streaming, server-streaming and bidirectional calls.
[Example source and expected output](../examples/greeter/README.md)

| Task | Read |
|---|---|
| Generate and use protobuf messages | [Generate your first message](guides/first-message.md) |
| Send a protobuf update and apply it locally | [Encode once, reuse a buffer and merge typed or received data](guides/performance.md) |
| Run Google's unmodified Rust bindings on a pure-Rust kernel | [Kernel coverage](upb.md), [conformance by backend](evidence/kernel-byte-runs/conformance.md), [C upb timings](benchmarks/README.md#google-wire-kernel) and [C++ comparison](evidence/kernel-clone-20261207/README.md) |
| Read and edit protobuf at runtime from a descriptor set | [Native reflection with `DescriptorPool` and `DynamicMessage`](guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors) |
| Build a gRPC service | [Generated client and server guide](grpc.md) |
| Use streaming calls | [RPC shapes](guides/rpc-shapes.md) |
| Tune connections and scheduling | [Transport controls](guides/transport-controls.md) |
| Configure code generation | [Codegen guide](guides/codegen.md) |
| Build alloc-only native messages | [Cortex setup and limits](guides/alloc-only.md) |
| Retain selected byte payloads | [Byte storage and input lifetimes](guides/bytes.md) |
| Store unique map entries in key order | [Ordered maps](guides/maps.md) |
| Choose lazy or owned nested messages | [Storage choices](guides/codegen.md#owned-nested-message-fields), [codec benchmark commands](benchmarks/running.md#message-codecs) |
| Keep Tonic transport and adopt pbrs messages | [Tonic adapter](../protobuf-tonic/README.md), [migration guide](guides/migration.md) |
| Keep Prost messages and adopt the native transport | [Runnable Tonic ports](../examples/tonic-ports/README.md), [compare migration paths](guides/comparison.md#choose-a-migration-path) |
| Check feature and wire compatibility | [Tonic/Prost parity audit](parity.md), [gRFC inventory](grfc.md), [official interoperability cases by peer and direction](../tests/interop/README.md) |
| Co-host with axum/Tower or serve gRPC-Web | [gRPC guide](grpc.md#message-codecs-and-tower-integration), [axum co-host example](../examples/axum-cohost/README.md) |
| Add authentication and middleware | [Interceptors](guides/interceptors.md) |
| Deploy and operate a service | [TLS, limits and shutdown](guides/production-service.md), [operations](guides/operations.md) |
| Review runtime and generator changes | [Evidence guide](evidence/README.md) |
| Check release readiness | [Release checklist](release-readiness.md), [recorded checks](status.md), [release policy](RELEASE.md), [changelog](../CHANGELOG.md) |
| Compare native gRPC and Tonic with the same message codec | [Client and server results with Prost](evidence/grpc-endpoints-20261216/README.md), [benchmark commands](benchmarks/running.md), [all workloads including codec-only tests](benchmarks.md) |
| Evaluate the kernel, bindings or gRPC performance goals | [Targets and comparison rules](ROADMAP.md#goal-and-next-milestone), [measured results against upb, Prost and Tonic](scoreboard.md#product-goals), [current work queue](../TODO.md) |

For exact API signatures, see [docs.rs/pbrs](https://docs.rs/pbrs),
[docs.rs/pbrs-grpc](https://docs.rs/pbrs-grpc), and
[docs.rs/protobuf-tonic](https://docs.rs/protobuf-tonic), or run
`cargo doc --workspace --no-deps --open`. Check the
[support policy](support-policy.md) and [implementation status](status.md)
for supported versions and remaining compatibility work.

Implementation details live in [architecture](architecture.md),
[runtime design](design.md) and [design decisions](decisions/README.md).
To select contributor work, run `python3 scripts/plan-status.py --ready` from
the repository root. Each [task card](plan/world-class/tasks.json) records
its dependencies and acceptance criteria.
The [full documentation map](documentation-map.md) links the behavior
references, test tools and historical evidence.
