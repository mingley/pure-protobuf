# pbrs

**Protocol Buffers and gRPC for Rust.** Generate typed messages from `.proto` files
or use descriptors and reflection at runtime. You can switch the message codec
and the HTTP/2 transport independently.

[**Benchmark tables**](docs/benchmarks/README.md) · [Quick start](#quick-start) · [API](https://docs.rs/pbrs) · [Guides](docs/README.md) · [Migrate from Prost or Tonic](docs/guides/comparison.md#choose-a-migration-path)

<a id="performance-and-stack-selection"></a>
## Benchmarks

[**All results, versions and raw data**](docs/benchmarks/README.md) · [1.5× target](docs/benchmarks/README.md#target-coverage) · [Reproduce](docs/benchmarks/running.md) · [Performance gaps](docs/gap-audit.md)

| Local measurements · Dec 14–16, 2026 | pbrs | Peer |
| --- | ---: | ---: |
| [Encode 256 packed IDs after parsing](docs/benchmarks/README.md#generated-rust) | **76 ns** | 969 ns Prost |
| [Build 256 packed IDs from a range](docs/benchmarks/README.md#generated-rust) | 81 ns | **53 ns** Prost |
| [Parse and sum 64 KiB of shared fixed32](docs/evidence/packed-fixed-shared/README.md) | **2.93 µs** | 22.05 µs Prost |
| [Parse 256 booleans, Google bindings](docs/benchmarks/README.md#google-wire-kernel) | **217 ns** | 514 ns C upb |
| [Parse 1,024 empty byte strings](docs/evidence/kernel-neighbor-copies/table.md) | **0.52 µs** | 9.77 µs C upb |
| [Parse 1,024 × 8 B, draws from 32 labels](docs/evidence/kernel-neighbor-copies/README.md) | **5.08 µs** | 10.09 µs C upb |
| [Parse 1,024 × 8 B, all distinct](docs/evidence/kernel-neighbor-copies/README.md) | 21.94 µs | **10.02 µs** C upb |
| [Parse 1,024 values, every eighth empty](docs/evidence/kernel-neighbor-copies/README.md) | 20.05 µs | **10.16 µs** C upb |
| [Clone 256 fixed64 values](docs/benchmarks/README.md#google-wire-kernel) | **177 ns** | 935 ns C upb |
| [Clone 1,024 × 8 B, draws from 32 labels](docs/evidence/kernel-neighbor-copies/README.md) | **4.07 µs** | 6.52 µs C upb |
| [Clone 1,024 × 8 B, all distinct](docs/evidence/kernel-neighbor-copies/README.md) | 27.41 µs | **6.57 µs** C upb |
| [Clone 1,024 × 8 B, 512 adjacent pairs](docs/evidence/kernel-neighbor-copies/README.md) | 17.49 µs | **6.54 µs** C upb |
| [Write 120 packed int64s, Google bindings](docs/benchmarks/README.md#google-wire-kernel) | **297 ns** | 341 ns C upb |
| [Write a mixed message, Google bindings](docs/benchmarks/README.md#google-wire-kernel) | 1,007 ns | **852 ns** C upb |
| [Parse 256 fixed64, Google bindings](docs/benchmarks/README.md#google-wire-kernel) | 211 ns | **96 ns** C upb |
| [SX protobuf, both driver orders](docs/benchmarks/README.md#sx-workloads) | **10 wins** | 0 Prost wins |
| [SX Large, parse a slice and read every field](docs/benchmarks/README.md#reading-every-sx-field) | 289.5 µs | **285.7 µs** Prost |
| [Unary gRPC, both endpoints](docs/benchmarks/README.md#grpc-with-the-same-codec) | **82,023 RPC/s** | 47,400 RPC/s Tonic |
| [Unary gRPC, p99](docs/benchmarks/README.md#grpc-with-the-same-codec) | **259 µs** | 456 µs Tonic |
| [Four replies, both endpoints](docs/benchmarks/README.md#grpc-with-the-same-codec) | 39,075 RPC/s | **43,048 RPC/s** Tonic |
| [Four replies over TLS, p99](docs/benchmarks/README.md#grpc-with-the-same-codec) | 932 µs | **741 µs** Tonic |

The gRPC rows use Prost on both sides, 1 KiB messages and eight calls in
flight. All RPCs use plaintext unless marked TLS. SX uses reconstructed inputs. In the
[broader 140-case survey](docs/benchmarks/README.md#generated-rust),
pbrs led in 70 cases, Prost in 60, and 10 varied across runs.
**33 of 140** cleared 1.5× in all three runs. Twelve cleared 2×.

[Against grpc-go on three cores](docs/benchmarks/README.md#unary-client-update),
the generated pbrs client delivered **1.11–1.42× Tonic’s throughput**
on one client core and used 33–50% less client CPU per unary RPC.
The earlier one-core server comparison included a Tonic win.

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
