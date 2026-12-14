# pbrs

**Protocol Buffers and gRPC for Rust.** Generate typed messages from `.proto` files
or use descriptors and reflection at runtime. You can switch the message codec
and the HTTP/2 transport independently.

[Quick start](#quick-start) · [API](https://docs.rs/pbrs) · [Guides](docs/README.md) · [Migration from Prost or Tonic](docs/guides/comparison.md#choose-a-migration-path)

<a id="performance-and-stack-selection"></a>
## Benchmarks

### Protobuf vs. Prost 0.14.4

**Dec 14, 2026 · [`754d694`](docs/evidence/readme-20261214/README.md#protobuf-with-owned-output).**
Across 28 fixtures and five operations, **pbrs won 70 of 140 comparisons**
in all three runs. Prost won 60, and 10 varied. pbrs reached 3× on seven.

| Generated message and operation | pbrs | Prost | Prost time ÷ pbrs time |
| --- | ---: | ---: | ---: |
| 256 packed IDs · first encode after parsing | 76 ns | 969 ns | 12.47–13.39× |
| 256 packed IDs · decode and sum every ID | 248 ns | 767 ns | 3.04–3.47× |
| 256 packed IDs · build from scratch | 100 ns | 57 ns | 0.57× |
| Person · first encode after parsing | 52 ns | 73 ns | 1.39–1.41× |
| Person · decode and read every field | 325 ns | 256 ns | 0.78–0.79× |

Times are medians. Ratios span the three runs and favor pbrs above 1.
Encoding excludes parsing and returns owned bytes. pbrs can reuse packed input.

### gRPC vs. Tonic 0.14.6

**Dec 3, 2026 · [`bc4f20b`](docs/evidence/grpc-matched-endpoints-20261203/README.md).**
All four pairings used Prost, one plaintext loopback connection, eight
calls in flight and 1 KiB per message. These are medians across four runs.

| Client → server | Unary RPC/s | Unary p99 | Four-reply RPC/s | Four-reply p99 |
| --- | ---: | ---: | ---: | ---: |
| Tonic → Tonic | 44,873 | 442 µs | 36,367 | 695 µs |
| Tonic → pbrs-grpc | 54,592 | 426 µs | 36,902 | 727 µs |
| pbrs-grpc → Tonic | 56,086 | 381 µs | 53,685 | 393 µs |
| pbrs-grpc → pbrs-grpc | 83,690 | 264 µs | 43,372 | 755 µs |

With a pbrs-grpc client, the native server delivered **1.50×** Tonic's unary
throughput and **0.80×** its four-reply throughput (median paired ratios).

In a [Dec 11 client test at `7235370`](docs/evidence/grpc-client-four-reply-20261211/README.md),
pbrs-grpc completed 99.19–99.68% of 16,000 four-reply offers/s against a
Tonic server. Tonic's client completed 93.02–97.58%. Both missed the 99%
target at 32,000/s. All results are from single-host tests.

[All 140 comparisons](docs/evidence/readme-20261214/README.md#all-28-message-fixtures) · [CPU and allocations](docs/evidence/readme-20261214/README.md#grpc-with-the-same-codec) · [Reproduce the comparison](docs/evidence/readme-20261214/README.md#reproduce-the-comparison) · [Other workloads](docs/benchmarks.md)

<a id="quick-start-install-generate-use"></a>
## Quick start

To try gRPC, install Rust and `protoc`, then run the example from the repository root.

```sh
cargo run --locked -p pbrs-grpc-example-greeter
```

The [Greeter](examples/greeter/README.md) starts a local server, exercises
all four RPC shapes, prints `hello world` and shuts down.

<a id="code-generation-options"></a>
For protobuf alone, [generate your first Rust message](docs/guides/first-message.md).
You can also [build from a checked descriptor set](docs/guides/codegen.md#generating-from-a-checked-descriptor-set)
or [read messages dynamically](docs/guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors).

<a id="workspace-crates"></a>
<a id="support-matrix"></a>
## Which crate do I need?

| Crate | Use it for | Published | Minimum Rust |
| --- | --- | ---: | ---: |
| [`pbrs`](https://crates.io/crates/pbrs) | Messages, code generation, reflection, JSON and text | 0.2.4 | 1.85 |
| [`pbrs-grpc`](pbrs-grpc/README.md) | Native gRPC clients and servers with pbrs or [Prost messages](examples/tonic-ports/README.md) | 0.1.3 | 1.85 |
| [`protobuf-tonic`](protobuf-tonic/README.md) | Keep Tonic 0.14 and switch to pbrs messages | 0.1.3 | 1.88 |

<a id="why-use-pbrs"></a>
## Compatibility

The native bindings passed [6,540 Google conformance cases](docs/evidence/reflection-bool-write/README.md#compatibility-checks)
for proto2, proto3 and Edition 2023. [Edition 2024](docs/edition-2024.md) has partial support.
The [Rust kernel for Google-generated bindings](docs/upb.md) is experimental.

[Platform support](docs/status.md#workspace-and-ci) · [Feature parity](docs/parity.md) · [gRFC coverage](docs/grfc.md) · [Production guide](docs/guides/production-service.md) · [Release notes](CHANGELOG.md) · [Contribution roadmap](docs/gap-audit.md)

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License, Version 2.0](LICENSE-APACHE).
