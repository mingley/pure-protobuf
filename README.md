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

With `pbrs = "0.3"` and default features, you can try a built-in type immediately.

> [!NOTE]
> This page describes main, which will be released as `pbrs` 0.3.0. Until then,
> crates.io has 0.2.4, which has its own [documentation](https://docs.rs/pbrs/0.2.4).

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

Local medians on shared x86-64 Linux, December 19, 2026. The three packed
integer rows ran December 31 on a different host. Ratios use
paired runs. Above 1× favors pbrs. CPU times include drop. gRPC compares
complete stacks with Prost on both endpoints and 1 KiB per message.

| Workload | Unit | pbrs | Peer | Peer result | Relative speed |
| --- | --- | ---: | --- | ---: | ---: |
| 256 shuffled `uint64` · parse and read | CPU ns | 400.2 | Prost | 2,062 | 5.17× |
| 256 shuffled `uint32` · parse and read | CPU ns | 557.2 | Prost | 2,868 | 5.15× |
| 256 shuffled `uint32` · round trip | CPU ns | 214.8 | Prost | 6,168 | 28.44× |
| 1,024 distinct byte strings · parse | CPU ns | 550.6 | C upb FASTTABLE | 5,032 | 9.33× |
| 1,024 distinct byte strings · scan | CPU ns | 1,478 | C upb FASTTABLE | 2,358 | 1.62× |
| GoogleMessage2 · parse, change a field, serialize | CPU ns | 487.9 | C upb FASTTABLE | 1,431 | 2.93× |
| GoogleMessage2 · parse, change every part, serialize | CPU ns | 1,969 | C upb FASTTABLE | 1,582 | 0.81× |
| gRPC · unary | RPC/s | 64,410 | Tonic | 40,871 | 1.625× |
| gRPC · 4 streamed replies | RPC/s | 37,902 | Tonic | 29,888 | 1.210× |
| gRPC · 128 streamed replies | RPC/s | 6,093 | Tonic | 4,501 | 1.342× |
| gRPC · 128 uploads | RPC/s | 7,021 | Tonic | 5,404 | 1.334× |
| gRPC · 8 ping-pongs | RPC/s | 7,678 | Tonic | 7,428 | 1.046× |

In the [full matrix](docs/benchmarks/README.md#grpc-with-the-same-codec),
both native pairs led Tonic on median throughput in nine workloads.
Only four with Prost and six with generated pbrs won all six blocks.
With the client fixed at Tonic, the server reached 0.960× on Prost
ping-pong and 0.957× with pbrs. Eight-message uploads regressed
against the previous pair. See the [longer repeat](docs/evidence/scheduling-20261219/readers/uploads.md).
Later server changes reached [1.11× on those uploads](docs/evidence/upload-placement-20261231/README.md)
and [1.16× to 1.65× on ping-pong](docs/evidence/lone-pingpong-20261231/README.md)
on another host. Long ping-pong calls, four at a time, trail at 0.978×.

Against a [fixed Tonic server](docs/benchmarks/README.md#two-replies-from-a-fixed-tonic-server)
at 1,024 concurrent calls on a later host, the native client led Tonic by
7.5% in throughput with first-reply p99 at 41.0 vs 48.0 ms. It opens
[streams in arrival order](docs/evidence/slot-order-20261231/). None of the scheduled runs qualified for
a latency comparison.

The experimental Google kernel led FASTTABLE in 279 of 310 cases in a
[later run](docs/evidence/kernel-lists-20261231/) on December 31, which
also supplies the GoogleMessage2 rows. FASTTABLE still won seven of
ten mixed-record cases that change every part of a message. The native decoder
led Prost in all 24 [packed full reads](docs/evidence/packed-windows-20261231/)
on one Intel host. On [36 other inputs](docs/evidence/native-nested-20261231/)
it led 35 parses and 35 full reads. Prost still builds many small messages
faster.

[Full results, versions and allocation counts](docs/benchmarks/README.md) ·
[Run locally](docs/benchmarks/running.md)

## Deployment

Read the [production guide](docs/guides/production-service.md) for TLS,
resource limits and shutdown. The [compatibility table](docs/status.md)
covers proto2, proto3 and Editions 2023 and 2024.
The [kernel for Google-generated bindings](docs/upb.md) is experimental.

[Migration](docs/guides/comparison.md#choose-a-migration-path) ·
[Release notes](CHANGELOG.md) · [Security](SECURITY.md) · [Contributing](TODO.md)

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License, Version 2.0](LICENSE-APACHE).
