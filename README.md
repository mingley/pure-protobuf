# pbrs

**Protocol Buffers and gRPC in pure Rust.** Generate messages with the API of
Google's Rust protobuf. Use them in your Tonic service, or run them on our own
gRPC server and client.

[Get started](#get-started) · [Guides](docs/README.md) · [Benchmarks](docs/benchmarks/README.md) · [What works today](docs/status.md) · [API](https://docs.rs/pbrs)

<a id="benchmarks"></a>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/benchmarks/charts/headline-dark.svg">
  <img src="docs/benchmarks/charts/headline.svg" width="760" alt="Bar chart of typical speed, where 1× is equal. pbrs messages lead Prost clearly on parsing, reading and serializing, and slightly on building. pbrs-grpc leads Tonic on all four kinds of call.">
</picture>

The chart is drawn from [raw samples in this repository](docs/benchmarks/README.md).
Prost still builds many small messages faster, and short ping-pong calls are
close to Tonic. We have not yet timed current pbrs messages inside a Tonic
server. The [benchmarks](docs/benchmarks/README.md) show the wins, the losses
and how to repeat a run.

<a id="support-matrix"></a>

## Get started

| You want to | Use | Start here |
| --- | --- | --- |
| Use pbrs messages in a Tonic service | `pbrs` + `protobuf-tonic` | [Use pbrs messages with Tonic](docs/guides/tonic.md) |
| Build a gRPC server and client | `pbrs` + `pbrs-grpc` | [Build your first service](docs/guides/first-service.md) |
| Read and write Protobuf | `pbrs` | [Generate your first message](docs/guides/first-message.md) |

Messages and transport are separate choices, so you can change one and keep
the other. Not sure? [Compare the options](docs/guides/comparison.md).

> [!NOTE]
> This page describes `main`, which will be released as `pbrs` 0.3 and
> `pbrs-grpc` and `protobuf-tonic` 0.2. crates.io still has `pbrs` 0.2.4, with
> [its own documentation](https://docs.rs/pbrs/0.2.4). The guides show how to use
> `main` until then.

### Messages

`build.rs` turns your schema into Rust types.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/person.proto"], &["proto"])?;
    Ok(())
}
```

Then build, encode and read them.

```rust
use pbrs::{prelude::*, proto};

include!(concat!(env!("OUT_DIR"), "/person.rs"));

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let person = proto!(Person { name: "Ada Lovelace", id: 42 });
    let bytes = person.serialize()?;
    println!("{}", Person::parse(&bytes)?.name());
    Ok(())
}
```

### Services

Implement the generated trait and serve it.

```rust
impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let message = format!("Hello, {}!", request.get_ref().name());
        Ok(Response::new(proto!(HelloReply { message: message })))
    }
}

GreeterServer::new(MyGreeter).serve(addr).await?;
```

To see all four kinds of call without writing anything, install `protoc` and
run the [Greeter example](examples/greeter/README.md) from this checkout:

```sh
cargo run --locked -p pbrs-grpc-example-greeter
```

## What you get

- **Complete schemas.** Proto2, proto3, Editions 2023 and 2024, JSON, text
  format, extensions and reflection. Native messages passed all 6,540 cases of
  [Google's conformance suite](docs/status.md#protobuf-compatibility) on
  December 20, 2026. The suite stops at Edition 2023, so our own tests cover 2024.
- **A full gRPC stack.** TLS, deadlines, retries, load balancing, health
  checks, metrics and optional xDS. Some parts have
  [limits](docs/status.md#partly-supported).
- **No C library to build or link.** You need `protoc` only to compile
  schemas, and you can [build without it](docs/guides/codegen.md#build-without-protoc).
- **Evidence you can check.** [Every study](docs/evidence/README.md) keeps its
  method and results, including changes that did not work.

## The crates

| Crate | What it does | Minimum Rust |
| --- | --- | ---: |
| [`pbrs`](https://crates.io/crates/pbrs) | Messages, code generation, reflection, JSON and text | 1.85 |
| [`pbrs-grpc`](pbrs-grpc/README.md) | gRPC server and client, for pbrs or Prost messages | 1.85 |
| [`protobuf-tonic`](protobuf-tonic/README.md) | pbrs messages on Tonic 0.14 | 1.88 |

An experimental [kernel for Google's own Rust bindings](docs/upb.md) also lives
in `pbrs`.

## Before production

The project is young. Read [what works today](docs/status.md) and follow the
[production guide](docs/guides/production-service.md) for TLS, limits and
shutdown. Report vulnerabilities through the [security policy](SECURITY.md).

[Release notes](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Architecture](docs/architecture.md)

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License, Version 2.0](LICENSE-APACHE).
