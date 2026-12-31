# pbrs guides

[Generate your first message](guides/first-message.md) or [run the Greeter service](../examples/greeter/README.md).
If you already use Prost or Tonic, [choose a migration path](guides/comparison.md#choose-a-migration-path).
You can change the message types and the transport separately.

## Protocol Buffers

| Task | Guide |
| --- | --- |
| Generate Rust types | [Build scripts and plugins](guides/codegen.md) · [Build without protoc](guides/codegen.md#generating-from-a-checked-descriptor-set) · [Bare metal](guides/alloc-only.md) |
| Work with a schema at runtime | [Descriptors and dynamic messages](guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors) |
| Choose field storage | [Nested messages](guides/codegen.md#owned-nested-message-fields) · [Bytes and lifetimes](guides/bytes.md) · [Ordered maps](guides/maps.md) |
| Send and apply updates | [Buffer reuse and merging](guides/performance.md) |
| Check compatibility | [Edition 2024](edition-2024.md) · [Google-generated Rust bindings](upb.md) |

## gRPC

| Task | Guide |
| --- | --- |
| Build a client and server | [Native gRPC](grpc.md) · [Unary and streaming examples](guides/rpc-shapes.md) |
| Integrate an existing stack | [Tonic transport](../protobuf-tonic/README.md) · [Prost messages](../examples/tonic-ports/README.md) · [Axum and Tower](../examples/axum-cohost/README.md) |
| Deploy a service | [TLS, overload and shutdown](guides/production-service.md) · [Certificates, SPIFFE and revocation](guides/tls.md) · [Interceptors](guides/interceptors.md) · [Health and diagnostics](guides/operations.md) |
| Tune calls | [Connections](guides/transport-controls.md) · [Retries](retry-contract.md) · [Resource limits](resource-budgets.md) |
| Check interoperability | [Feature comparison](parity.md) · [gRFC coverage](grfc.md) · [Peer tests](../tests/interop/README.md) |

## Reference

- **API** · [pbrs](https://docs.rs/pbrs) · [pbrs-grpc](https://docs.rs/pbrs-grpc) · [protobuf-tonic](https://docs.rs/protobuf-tonic)
- **Performance** · [Benchmark tables](benchmarks/README.md) · [Reproduce the measurements](benchmarks/running.md)
- **Contributing** · [Architecture](architecture.md) · [Test commands](documentation-map.md) · [Open work](../TODO.md) · [Release procedure](RELEASE.md)
- **Releases** · [Implementation status](status.md) · [Support policy](support-policy.md) · [Changelog](../CHANGELOG.md) · [Report a vulnerability](../SECURITY.md)

To build the API reference for this checkout, run
`cargo doc --locked --workspace --no-deps --open` from the repository root.
