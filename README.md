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

Local medians on shared x86-64 Linux, December 19, 2026. Ratios use
paired runs. Above 1× favors pbrs. CPU times include drop. gRPC compares
complete stacks with Prost on both endpoints and 1 KiB per message.

| Workload | Unit | pbrs | Peer | Peer result | Relative speed |
| --- | --- | ---: | --- | ---: | ---: |
| 256 shuffled `uint64` · parse and read | CPU ns | 567 | Prost | 1,228 | 2.14× |
| 256 shuffled `uint32` · parse and read | CPU ns | 2,104 | Prost | 1,919 | 0.91× |
| 256 shuffled `uint32` · round trip | CPU ns | 207 | Prost | 4,326 | 20.88× |
| 1,024 distinct byte strings · parse | CPU ns | 531 | C upb FASTTABLE | 5,221 | 10.26× |
| 1,024 distinct byte strings · scan | CPU ns | 2,529 | C upb FASTTABLE | 2,390 | 0.93× |
| gRPC · unary | RPC/s | 84,558 | Tonic | 46,150 | 1.85× |
| gRPC · 4 streamed replies | RPC/s | 55,993 | Tonic | 42,799 | 1.32× |
| gRPC · 128 streamed replies | RPC/s | 10,073 | Tonic | 7,467 | 1.26× |

The experimental Google kernel can defer editable storage. FASTTABLE
won all ten mixed-record comparisons that requested mutable access.
With a fixed Tonic server, the native client reached 0.74× Tonic's
throughput on 128-message uploads in the short run and 1.04× in the
longer check. See the endpoint tables for fixed-peer comparisons.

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
