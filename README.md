# pbrs

[![Crates.io](https://img.shields.io/crates/v/pbrs.svg)](https://crates.io/crates/pbrs)
[![Documentation](https://docs.rs/pbrs/badge.svg)](https://docs.rs/pbrs)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

Pure Protobuf provides a Rust Protocol Buffers runtime and code generator
(`pbrs`) with the Google protobuf v4 application API, and a native HTTP/2
gRPC client and server (`pbrs-grpc`). You can adopt either layer independently:
keep Tonic with `pbrs` messages through `protobuf-tonic`, or keep Prost
messages with the native transport. [Compare migration paths](docs/guides/comparison.md#choose-a-migration-path)

With Rust and `protoc` installed, run `cargo run -p pbrs-grpc-example-greeter`
from the repository root. It starts a local server, exercises all four RPC
shapes, prints `hello world`, and exits.
[Greeter source and tests](examples/greeter/README.md) · [Documentation](docs/README.md)
· [gRFC coverage](docs/grfc.md) · [Tonic/Prost parity](docs/parity.md)
· [Benchmark results](docs/benchmarks.md) · [Run benchmarks](docs/benchmarks/running.md)

Native generated bindings have conformance coverage through Protocol Buffers Edition 2023.
Edition 2024 generation supports a [defined subset](docs/edition-2024.md).
See the [support policy](docs/support-policy.md)
for supported versions and deployment guidance.
The [benchmark results](docs/benchmarks.md) show measured improvements and remaining
CPU, allocation and bulk losses. Each result names its tested commit.
See the [release record](docs/release-readiness.md#published-versions) for
the published source and the [implementation status](docs/status.md) for
compatibility and production qualification.

If you use proto2 messages with required children or MessageSet, regenerate
bindings to get the [merge](docs/evidence/grpc-required-merge-20261026/README.md)
and [MessageSet](docs/evidence/grpc-parity-and-costs-20261027/README.md) fixes.
Contributors should start with [what to work on next](TODO.md).

Regenerate bindings to let lazy child getters reuse earlier wire validation.
Applications that read or mutate nested trees can also select
[`Config::owned_message_fields(true)`](docs/guides/codegen.md#owned-nested-message-fields).
The default lazy profile supports partial reads and forwarding unchanged
messages. For a duplicate nested field, the codegen guide compares the default,
boxing just that field, and Prost, including the cost of forwarding a 32 KiB
unread child. [Choose storage for a specific field](docs/guides/codegen.md#box-selected-nested-fields)

<a id="why-use-pbrs"></a>
## Features

- **Google protobuf v4 API:** generated types use `Parse`, `Serialize`, `Clear`, `proto!`,
  `ProtoStr`, `RepeatedView`, and `DynamicMessage`.
- **Native binding conformance.** Google's v35.1 runner passed 5,631
  binary/JSON cases and 909 text cases using the project's generated bindings.
  [Conformance coverage by backend](docs/upb.md#protobuf-conformance-by-rust-backend)
- **Native descriptors and reflection.** `DescriptorPool` loads a binary
  `FileDescriptorSet`. `DynamicMessage` reads and edits messages without a
  generated Rust type. The runtime supports proto2, proto3, Edition 2023,
  well-known types, JSON and text format. [Read and edit a message from descriptors](docs/guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors)
- **Storage:** small-string optimization, zero-allocation
  empty collections, lazy materialization after wire validation, and specialized
  packed-scalar handling are built into the runtime.

Native `pbrs` bindings use the Google v4 application traits. Callers that use
`prost::Message` can keep their generated types with the native transport's
Prost codec. For Google's unmodified `protoc --rust_out` bindings, the project
also provides an experimental pure-Rust kernel. Its compatibility report
covers the official binary runner, maps, encoding depth and remaining per-field
and extension UTF-8 differences. [Official kernel conformance results](docs/evidence/kernel-google-conformance-20261207/README.md) ·
[Google-generated bindings and kernel coverage](docs/upb.md) · [Performance targets](docs/scoreboard.md#product-goals) · [Open gaps and next agent tasks](docs/gap-audit.md)

## Quick start: install, generate, use

This quick start generates Rust from `proto/person.proto` during your Cargo
build. Direct `.proto` generation requires `protoc` on your `PATH`; see
[code generation options](#code-generation-options) if you want checked-in
descriptors instead.

1. Add `pbrs` as both a runtime and build dependency:

   ```toml
   [dependencies]
   pbrs = "0.2"

   [build-dependencies]
   pbrs = "0.2"
   ```

   To keep code generation out of your runtime dependency graph, disable
   default features on `[dependencies]` and enable only the runtime formats you
   use:

   ```toml
   [dependencies]
   pbrs = { version = "0.2", default-features = false, features = ["json", "text"] }

   [build-dependencies]
   pbrs = { version = "0.2", default-features = false, features = ["codegen"] }
   ```

2. Add a proto file at `proto/person.proto`:

   ```protobuf
   syntax = "proto3";
   package tutorial;

   message Person {
     string name = 1;
     int32 id = 2;
     string email = 3;
     repeated string phones = 4;
   }
   ```

3. Generate Rust in `build.rs`:

   ```rust
   fn main() -> Result<(), Box<dyn std::error::Error>> {
       pbrs::codegen::compile_protos(&["proto/person.proto"], &["proto"])?;
       Ok(())
   }
   ```

4. Include and use the generated type:

   ```rust
   use pbrs::prelude::*;

   include!(concat!(env!("OUT_DIR"), "/person.rs"));

   fn main() -> Result<(), Box<dyn std::error::Error>> {
       let mut person = Person::new();
       person.set_name("Ada Lovelace");
       person.set_id(42);
       person.set_email("ada@example.com");
       person.phones_mut().push("555-0100");

       let bytes: Vec<u8> = person.serialize()?;
       let decoded = Person::parse(&bytes)?;

       assert_eq!(decoded.name(), "Ada Lovelace");
       assert_eq!(decoded.id(), 42);

       println!("Parsed: {} (ID: {})", decoded.name(), decoded.id());
       Ok(())
   }
   ```

For protos that define services, `compile_protos` emits native `pbrs-grpc`
stubs by default. tonic users must opt in with
[`Config::emit_tonic_stubs(true)`](protobuf-tonic/README.md).

### Cargo features (`pbrs`)

| Feature | Default | What it enables |
|---|---|---|
| `std` | Yes | Standard-library runtime support (enabled automatically on non-`none` OS targets unless `alloc-only` is selected on a bare-metal target). |
| `codegen` | Yes | Build-time generator (`pbrs::codegen`) and `protoc-gen-pbrs` binary support. |
| `reflect` | Yes | [Read and edit a message using runtime descriptors](docs/guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors) with `DescriptorPool` and `DynamicMessage`. |
| `json` | Yes | ProtoJSON parsing and serialization (`serde` / `serde_json`), including `FieldMask` and `Any`. |
| `text` | Yes | Protocol Buffers text-format parsing and serialization. |
| `conformance` | Yes | Shared `pbrs::wkt` (`Timestamp`, `Duration`, `Any`, `FieldMask`, `Struct`, wrappers) and conformance types. |
| `alloc-only` | No | Bare-metal (`target_os = "none"`) binary-wire runtime profile; see the [alloc-only guide](docs/guides/alloc-only.md). |

A binary-only runtime consumer can use
`pbrs = { version = "0.2", default-features = false }` to skip compiling code
generation, reflection, JSON, text format, and bundled WKT bindings.

## Which crate do I need?

<a id="workspace-crates"></a>

| Need | Use | Published version | Status |
|---|---|---|---|
| Protocol Buffers messages, reflection, JSON/text, or code generation | [`pbrs`](https://crates.io/crates/pbrs) | `0.2.4` | Core runtime and generator |
| Native gRPC client and server | [`pbrs-grpc`](pbrs-grpc/README.md) | `0.1.3` | Supported `0.1.x` line |
| Tonic 0.14+ with `pbrs` messages | [`protobuf-tonic`](protobuf-tonic/README.md) | `0.1.3` | Supported `0.1.x` line |
| Runnable service with health and reflection | [`examples/greeter`](examples/greeter/README.md) | — | Workspace example (`publish = false`) |

These versions shipped together on December 10, 2026. Dependency examples use
compatible minor requirements.
[v0.2.4 release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.4) · [Published release notes](CHANGELOG.md#release-0-2-4)
· [Unreleased changes](CHANGELOG.md#unreleased)

## Code generation options

Generating directly from `.proto` files needs `protoc`. Generating from a
previously compiled descriptor set does not run `protoc` during the application
build.

| Task | Needs `protoc`? | Notes |
|---|---|---|
| Build the core `pbrs` crate | No | The crate uses a bundled `FileDescriptorSet`. |
| Build the current `pbrs-grpc` or `protobuf-tonic` release | No | They build from checked descriptor sets. |
| Build the older `pbrs-grpc` / `protobuf-tonic` `0.1.0-alpha.1` crates | Yes | Those alphas predate the checked-descriptor change. |
| Run `compile_protos` or `protoc-gen-pbrs` on application `.proto` files | Yes | `protoc` must be on `PATH`. |
| Run `Config::compile_descriptor_set` from a checked descriptor set | No during the app build | Creating or updating the descriptor set still needs `protoc`. |

Use the same `pbrs` release for generation and runtime. If generated
code reports a missing `pbrs::rt` function, [check which versions your
build uses](docs/codegen-compatibility.md#troubleshoot-a-missing-runtime-helper).
See the [support matrix](#support-matrix) for `protoc` versions.

### Direct `.proto` generation with `build.rs`

Use this when your build environment has `protoc` available:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/person.proto"], &["proto"])?;
    Ok(())
}
```

Then include the generated file in `src/lib.rs` or `src/main.rs`:

```rust
include!(concat!(env!("OUT_DIR"), "/person.rs"));
```

### Checked descriptor set generation

Use this when you want application builds to avoid running `protoc`. First
create and check in a descriptor set with imports included:

```bash
protoc -I proto --include_imports --descriptor_set_out=proto/person.fds proto/person.proto
```

Then compile from that descriptor set:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .out_dir(std::env::var("OUT_DIR")?)
        .compile_descriptor_set("proto/person.fds", &["person.proto"], &["proto"])?;
    Ok(())
}
```

Descriptor targets use include-relative names such as `person.proto`. The
descriptor and available source imports are tracked for rebuilds. See the
[codegen guide](docs/guides/codegen.md) for native stubs, tonic stubs, and
messages-only generation.

Against this checkout, a consumer using a checked descriptor set can cold-build
messages, native stubs, and tonic stubs without `protoc` on its build `PATH`.
The older `0.1.0-alpha.1` adapter archives still require it.

### `protoc-gen-pbrs` plugin

Install or build the plugin binary:

```bash
cargo install --path . --bin protoc-gen-pbrs
```

Run `protoc` with the `--pbrs_out` flag:

```bash
protoc --pbrs_out=./gen --proto_path=./proto ./proto/hello.proto
```

Or use the helper script:

```bash
./scripts/gen.sh -I proto -o gen proto/your.proto
```

## gRPC choices

| Stack | Choose it when | Read more |
|---|---|---|
| `pbrs-grpc` native kernel | You want the native gRPC client and server. | [gRPC guide](docs/grpc.md), [`pbrs-grpc/README.md`](pbrs-grpc/README.md) |
| `protobuf-tonic` adapter | You already use tonic 0.14+ and can use regenerated `pbrs` stubs instead of `prost` messages. Middleware must accept those message traits. | [`protobuf-tonic/README.md`](protobuf-tonic/README.md) |

For a complete service with generated stubs, health checking, and server
reflection, see [`examples/greeter`](examples/greeter/README.md).

## Support matrix

Rustup selects Rust 1.100.0 from [`rust-toolchain.toml`](rust-toolchain.toml).
Standard CI and benchmark jobs use the same release. The table lists minimum
Rust versions for crate consumers and the checks that exercise them. Run
results and compiler versions are in the [evidence guide](docs/evidence/README.md).
Crate publication runs separately from pushes to `main`. See the
[release guide](docs/RELEASE.md).

The maintained crates and tools use **Rust language Edition 2024**, available
from rustc 1.85. Frozen reference/comparator and discarded-experiment
manifests keep their original edition for reproducibility. This is independent
of **Protocol Buffers Edition 2024**.

| Crate | Declared MSRV | CI checks | `protoc` | Stub default |
|---|---|---|---|---|
| [`pbrs`](README.md) | 1.85 | `msrv-core` 1.85 `--lib`, stable Linux + macOS | Not required to build the crate (bundled FileDescriptorSet). Required for `compile_protos` / `protoc-gen-pbrs`. | Messages; `.proto` `service` blocks emit native `pbrs-grpc` stubs |
| [`pbrs-grpc`](pbrs-grpc/README.md) | 1.85 | `msrv-core` 1.85 `--lib` and stalled-upload checks, `grpc-i686` 1.85 + stable, stable Linux + macOS | Builds from checked FileDescriptorSets (`0.1.0`, and older `0.1.0-alpha.2` / `0.1.0-alpha.3` previews). Regenerating descriptors or compiling application `.proto` requires `protoc`; the older `0.1.0-alpha.1` release also required it to build. | Native kernel (`compile_protos` default) |
| [`protobuf-tonic`](protobuf-tonic/README.md) | 1.88 | `msrv-tonic` 1.88 | Builds from the checked FileDescriptorSet (`0.1.0`, and older `0.1.0-alpha.2` / `0.1.0-alpha.3` previews). Direct `.proto` compilation requires `protoc`; the older `0.1.0-alpha.1` release also required it to build. | Call [`Config::emit_tonic_stubs(true)`](protobuf-tonic/README.md); not a `prost::Message` drop-in |
| [`examples/greeter`](examples/greeter/README.md) | 1.85 | Stable Linux (`--workspace`) + macOS onboarding | Required | Native kernel default |

**Untested / unsupported** (not a support commitment):

- tonic 0.12 and 0.13 are **unsupported**.
- Protocol Buffers Edition 2024 has descriptor and generated-consumer coverage
  for a [defined subset](docs/edition-2024.md); complete conformance beyond
  Edition 2023 is **not qualified**.
- Architectures other than x86-64 and AArch64 do not include the native gRPC
  built-in TLS provider. Plaintext and caller-owned rustls configurations are
  tested on `i686` Linux in `0.1.0` and the older `0.1.0-alpha.3` preview (the
  older published `0.1.0-alpha.2` release failed to build on `i686`); see
  [implementation status](docs/status.md) and the [native crate guide](pbrs-grpc/README.md).
- Windows CI is **untested**.

## Performance and stack selection

Start with the workload closest to yours. The project targets 3× Prost speed
per generated operation and, for each gRPC endpoint, 3× Tonic throughput
and at most one third of Tonic's p50 and p99 latency. Results vary by
operation. The December 7 survey reached 3× Prost on repeated encoding of
16 packed values, while Prost was faster at constructing the same message.
[Goals and results](docs/scoreboard.md#product-goals) ·
[Replay the saved survey](docs/benchmarks/running.md#replay-the-prost-survey) ·
[Matched gRPC endpoint tests](docs/benchmarks.md#compare-pbrs-with-tonic-and-prost)

For large payloads and copy behavior, also see
[Large payloads / zero-copy](docs/zero-copy.md).

## Conformance and testing

`pbrs` is tested against Google's official protobuf test suite:

| Suite | Recorded result | Scope |
|---|---:|---|
| Official `conformance_test_runner` v35.1 required tests (×2) | 5,631 binary + JSON, 0 unexpected failures | Pinned runner through Edition 2023 |
| Text format tests | 909 text tests, 0 unexpected failures | Pinned runner through Edition 2023 |
| Recommended tests (`--enforce_recommended`) | Passed with 0 unexpected failures | Does not imply every upstream suite |

The separate [`rust/test/shared` coverage](docs/status.md#skipped-rusttestshared-files)
lists its exclusions. The [enum-map repair](docs/evidence/shared-map-recovery.md)
and [closed-enum tests](docs/evidence/closed-enum-recovery.md) record the later
compatibility runs.

Run the conformance suite locally:

```bash
./scripts/fetch-protobuf.sh
./scripts/conformance.sh
```

## Documentation

The [documentation map](docs/documentation-map.md) helps you choose a guide.
For task status, use `python3 scripts/plan-status.py --ready`; for API details,
run `cargo doc --workspace --no-deps --open`.


| Topic | Start here |
|---|---|
| Architecture and crate boundaries | [Architecture overview](docs/architecture.md) |
| Runtime design and storage choices | [Design and internals](docs/design.md) |
| API and representation differences from Google's C-based upb kernel | [Relative to upb](docs/upb.md) |
| Measurements and known losses | [Benchmarks](docs/benchmarks.md) |
| Large payloads and copy behavior | [Large payloads / zero-copy](docs/zero-copy.md) |
| Supported features and conformance breakdown | [Implementation status](docs/status.md) |
| Native `pbrs-grpc` services | [Native gRPC kernel guide](docs/grpc.md) |
| Code generation, RPC shapes, interceptors, and operations recipes | [Task guides and recipes](docs/guides/rpc-shapes.md) |
| tonic 0.14+ integration | [Tonic adapter guide](protobuf-tonic/README.md) |
| Toolchain and `protoc` requirements | [Support matrix](#support-matrix) |
| Publishing policy | [Release policy](docs/RELEASE.md) |
| Roadmap and remaining work | [Implementation plan and scorecard](docs/ROADMAP.md) |
| Next contribution and audit findings | [Execution queue](TODO.md), [repository audit](docs/audit-2026-09-29.md), [task contracts](docs/plan/README.md) |
| gRPC performance work | [Performance plan](docs/plan/world-class/README.md) and [task cards](docs/plan/world-class/tasks.json) |
| Adopting pbrs in existing prost/tonic systems | [Adoption program](docs/plan/adoption/README.md) |
| Every-cell comparison against tonic and prost | [Workload comparison plan](docs/plan/dominance/README.md) |

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
