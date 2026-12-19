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
| 256 shuffled `uint64` · parse and read | CPU ns | 557.7 | Prost | 1,083 | 1.93× |
| 256 shuffled `uint32` · parse and read | CPU ns | 2,078 | Prost | 1,817 | 0.87× |
| 256 shuffled `uint32` · round trip | CPU ns | 200.5 | Prost | 4,148 | 20.60× |
| 1,024 distinct byte strings · parse | CPU ns | 550.6 | C upb FASTTABLE | 5,032 | 9.33× |
| 1,024 distinct byte strings · scan | CPU ns | 1,478 | C upb FASTTABLE | 2,358 | 1.62× |
| GoogleMessage2 · parse and edit access | CPU ns | 2,289 | C upb FASTTABLE | 624.9 | 0.27× |
| gRPC · unary | RPC/s | 51,685 | Tonic | 34,994 | 1.459× |
| gRPC · 4 streamed replies | RPC/s | 35,111 | Tonic | 29,616 | 1.234× |
| gRPC · 128 streamed replies | RPC/s | 5,538 | Tonic | 4,145 | 1.291× |
| gRPC · 128 uploads | RPC/s | 6,072 | Tonic | 5,888 | 1.049× |
| gRPC · 8 ping-pongs | RPC/s | 9,193 | Tonic | 7,750 | 1.149× |

In the [full loopback matrix](docs/evidence/scheduling-20261219/endpoints/cases.md),
both native pairs led Tonic by paired median in nine of nine workloads.
Generated pbrs ping-pong won just three of six blocks. With a fixed
Tonic peer, the native Prost server reached 0.910× on ping-pong and the
client reached 0.910× on 128 replies. Against the previous native build,
the longer Prost run lost 5.7% on ping-pong and 2.0% on 128 uploads.
Scheduling lag or missed offers ruled out every scheduled latency run.

In a [separate fixed-server test](docs/benchmarks/README.md#two-replies-from-a-fixed-tonic-server)
at 1,024 concurrent calls, the indexed client improved throughput by
9.1% over its predecessor and 6.0% over Tonic by median paired ratio.
First-reply p99 was 175 ms versus Tonic’s 57 ms. These closed-loop
results do not establish latency under scheduled load.

The experimental Google kernel led FASTTABLE in 228 of 280 cases.
FASTTABLE still won all ten mixed-record parses followed by mutable
access. The shipping decoder trailed Prost in seven of eleven shuffled
full reads.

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
