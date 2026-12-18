# pbrs

Protocol Buffers and gRPC for Rust. Generate Rust types from a schema, work with
descriptors at runtime, or add a gRPC service. You can change the message codec
and HTTP/2 transport independently.

[Guides](docs/README.md) · [API](https://docs.rs/pbrs) · [Benchmarks](docs/benchmarks/README.md) · [Architecture](docs/architecture.md)

<a id="support-matrix"></a>
## Choose a crate

| Crate | Use it for | Minimum Rust |
| --- | --- | ---: |
| [pbrs](https://crates.io/crates/pbrs) | Code generation, binary messages, reflection, JSON and text | 1.85 |
| [pbrs-grpc](pbrs-grpc/README.md) | Native gRPC with pbrs or [Prost messages](examples/tonic-ports/README.md) | 1.85 |
| [protobuf-tonic](protobuf-tonic/README.md) | pbrs messages on Tonic 0.14 | 1.88 |

## Quick start

With `pbrs = "0.2"` and default features, you can try a built-in type immediately.

```rust
use pbrs::{prelude::*, wkt::Timestamp};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stamp = Timestamp::new();
    stamp.set_seconds(42);
    let bytes = stamp.serialize()?;
    assert_eq!(Timestamp::parse(&bytes)?.seconds(), 42);
    Ok(())
}
```

For your own types, [compile a schema](docs/guides/first-message.md) or
[use a descriptor set](docs/guides/codegen.md#generating-from-a-checked-descriptor-set).
To run all four gRPC call shapes, install `protoc` and run the
[Greeter](examples/greeter/README.md) from this checkout.

```sh
cargo run --locked -p pbrs-grpc-example-greeter
```

## Benchmarks

Local medians on shared x86-64 Linux, December 18, 2026. Above 1× favors
pbrs. CPU times include drop. gRPC compares complete stacks over loopback
with Prost on both sides and 1 KiB per message.

| Workload | Unit | pbrs | Peer | Peer result | Relative speed |
| --- | --- | ---: | --- | ---: | ---: |
| 256 packed `uint64` · full read | CPU ns | 232 | Prost | 723 | 3.11× |
| 256 packed `uint64` · round trip | CPU ns | 156 | Prost | 1,641 | 10.51× |
| 1,024 distinct byte strings · parse | CPU ns | 22,766 | C upb | 9,812 | 0.43× |
| 1,024 distinct byte strings · clone | CPU ns | 1,124 | C upb | 6,369 | 5.67× |
| gRPC · unary | RPC/s | 87,476 | Tonic | 44,522 | 1.96× |
| gRPC · 4 streamed replies | RPC/s | 40,985 | Tonic | 39,009 | 1.05× |
| gRPC · 128 streamed replies | RPC/s | 4,774 | Tonic | 8,097 | 0.59× |

The experimental Google kernel can share immutable data across clones.
C upb deep-copies the payloads. Streaming results vary with CPU placement.

[Full results, versions and allocation counts](docs/benchmarks/README.md) ·
[Run locally](docs/benchmarks/running.md)

## Deployment

Read the [production guide](docs/guides/production-service.md) for TLS,
resource limits and shutdown. The [compatibility table](docs/status.md)
covers proto2, proto3, Edition 2023 and the supported parts of Edition 2024.
The [kernel for Google-generated bindings](docs/upb.md) is experimental.

[Migration](docs/guides/comparison.md#choose-a-migration-path) ·
[Release notes](CHANGELOG.md) · [Security](SECURITY.md) · [Contributing](TODO.md)

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License, Version 2.0](LICENSE-APACHE).
