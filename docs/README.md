# Documentation

Pick a starting point, or jump to the guide for your task.

## Start here

| You have | Follow |
| --- | --- |
| A Tonic service with Prost messages | [Make it faster](guides/tonic.md), with or without changing the messages |
| A new gRPC service to build | [Build your first gRPC service](guides/first-service.md) |
| A `.proto` file and no gRPC | [Generate your first message](guides/first-message.md) |
| A choice to make | [Compare pbrs-grpc, Tonic and gRPC-Go](guides/comparison.md) |

**On this page:** [Messages](#messages) · [gRPC](#grpc) · [Benchmarks and evidence](#benchmarks-and-evidence) · [Compatibility](#compatibility) · [Reference](#reference) · [Contributing](#contributing)

## Messages

- [Set up code generation](guides/codegen.md): build scripts, the plugin, Cargo features and builds without `protoc`
- [Use generated messages](guides/messages.md): every field type, with a cheat sheet
- [Use extensions and reflection](guides/reflection.md): typed extensions, descriptors and dynamic messages
- [Merge updates into a message](guides/performance.md): apply partial changes and reuse buffers

For special cases:

- [Share `bytes` without copying](guides/bytes.md)
- [Keep maps in order](guides/maps.md)
- [Build without the standard library](guides/alloc-only.md)

## gRPC

The [gRPC home page](grpc.md) lists every task. The most common ones:

| Task | Guide |
| --- | --- |
| Write unary and streaming methods | [Call shapes](guides/rpc-shapes.md) |
| Go to production | [TLS, limits and shutdown](guides/production-service.md) |
| Renew certificates, use SPIFFE or revocation lists | [TLS guide](guides/tls.md) |
| Add authentication and metadata | [Interceptors](guides/interceptors.md) |
| Add health checks, metrics and traces | [Operations](guides/operations.md) |
| Configure retries and load balancing | [Service config](service-config.md) |
| Tune connections | [Transport controls](guides/transport-controls.md) |
| Route with a control plane | [xDS](guides/xds.md) |

Examples you can run: [Greeter](../examples/greeter/README.md) ·
[Tonic examples ported](../examples/tonic-ports/README.md) ·
[One port with Axum](../examples/axum-cohost/README.md)

## Benchmarks and evidence

- [Results at a glance](benchmarks/README.md): charts against Prost, Tonic and C upb, with the losses
- Full tables: [messages](benchmarks/protobuf.md) · [Google kernel](benchmarks/google-kernel.md) · [gRPC](benchmarks/grpc.md)
- [Find a result by question](benchmarks.md)
- [Check or repeat the measurements](benchmarks/running.md)
- [Every study](evidence/README.md): the question, the answer and the method
- [Experiments that did not pay off](benchmarks/experiments.md)

## Compatibility

- [What works today](status.md), what works in part and what is missing
- [Migrate from Prost, Tonic or Google's crate](guides/migration.md)
- [Tonic and Prost, feature by feature](parity.md)
- [gRPC proposals](grfc.md)
- [Edition 2024](edition-2024.md)
- [Google-generated Rust bindings](upb.md) (experimental)

## Reference

- API: [pbrs](https://docs.rs/pbrs) · [pbrs-grpc](https://docs.rs/pbrs-grpc) · [protobuf-tonic](https://docs.rs/protobuf-tonic)
- Exact rules: [retries](retry-contract.md) · [name resolution](resolver-contract.md) · [credentials](credentials-contract.md) · [memory limits](resource-budgets.md)
- Project: [release notes](../CHANGELOG.md) · [support policy](support-policy.md) · [security](../SECURITY.md)

docs.rs covers the published versions. For the API of this checkout, run
`cargo doc --locked --workspace --no-deps --open`.

## Contributing

[How to contribute](../CONTRIBUTING.md) links the architecture, the tests to
run and the open work.
