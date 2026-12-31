# Set up code generation

Turn `.proto` files into Rust messages and gRPC stubs, from a build script or
from `protoc`. To read and write the types you get, see
[Use generated messages](messages.md).

**On this page**

- [Generate from a build script](#generate-from-a-build-script)
- [Choose the service stubs](#choose-the-service-stubs)
- [Build without protoc](#build-without-protoc)
- [Compile several files](#compile-several-files)
- [Use the protoc plugin](#use-the-protoc-plugin)
- [Cargo features](#cargo-features)
- [Choose how nested messages are stored](#choose-how-nested-messages-are-stored)
- [Set type and enum names](#set-type-and-enum-names)
- [Port a Prost or Tonic build](#port-a-prost-or-tonic-build)
- [Write a service without generated stubs](#write-a-service-without-generated-stubs)

<a id="1-using-buildrs-recommended"></a>
<a id="basic-compilation"></a>
<a id="using-buildrs"></a>

## Generate from a build script

Add `pbrs` twice in `Cargo.toml`: once for your application and once for the
build script. Keep both on the same version.

```toml
[dependencies]
pbrs = "0.3"
pbrs-grpc = "0.2"

[build-dependencies]
pbrs = "0.3"
```

You need `pbrs-grpc` only if the schema defines a `service`.

Create `build.rs` next to `Cargo.toml`. Pass the files to compile, then the
directories where `protoc` looks for imports.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

Include the generated file in `src/lib.rs` or `src/main.rs`.

```rust
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/service.rs"));
}
```

Run `cargo build`. The build script needs `protoc`. It uses the path set with
`Config::protoc_path`, then the `PROTOC` environment variable, then `PATH`.
To see which one it picked, print `selected_protoc_path()` and
`protoc_version()`.

Cargo reruns the script when an input file or an import changes.

<a id="2-configuring-stub-flavours"></a>
<a id="stub-generation-summary"></a>

## Choose the service stubs

By default, a service named `Foo` produces a `Foo` trait, a `FooClient` and a
`FooServer` that run on `pbrs-grpc`. Pick another target with one call on
`pbrs::codegen::Config`. If you make several calls, the last one wins.

| You want | Builder call | Plugin option |
| --- | --- | --- |
| Native client and server on `pbrs-grpc` | Default, or `.stubs(Stubs::Kernel)` | `stubs=kernel` |
| Client and server on Tonic 0.14 | `.emit_tonic_stubs(true)` | `stubs=tonic` |
| The same, with the module layout of `tonic-prost-build` | `.tonic_prost_layout(true)` | `tonic_prost_layout=true` |
| Tonic-shaped handlers on `pbrs-grpc` | `.tonic_compat(true)` | `stubs=compat` |
| Messages and enums only | `.stubs(Stubs::None)` | `stubs=none` |

This build script generates messages and a Tonic client, without a server.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .build_server(false)
        .compile_protos(&["proto/service.proto"], &["proto"])?;
    Ok(())
}
```

Tonic stubs need the adapter and Tonic itself.

```toml
[dependencies]
pbrs = "0.3"
protobuf-tonic = "0.2"
tonic = { version = "0.14", default-features = false, features = ["transport", "codegen", "router"] }

[build-dependencies]
pbrs = "0.3"
```

These settings adjust the stubs:

- `build_client(false)` and `build_server(false)` leave out one side.
- `generate_default_stubs(false)` makes every native handler mandatory. By
  default, a method you do not implement answers `UNIMPLEMENTED`.
- `use_arc_self(true)` gives native handlers an `Arc<Self>` receiver.
- `codec_path(path)` replaces `protobuf_tonic::ProtobufCodec` in Tonic stubs.
- `build_transport(false)` leaves `connect` out of Tonic clients. It needs Tonic's
  `transport` feature. Setting `codec_path` also turns it off, except with
  `tonic_prost_layout`.

### Keep the layout of tonic-prost-build

`tonic_prost_layout(true)` lets a Tonic service change its messages without
changing its module paths. It selects Tonic stubs and writes what
`tonic-prost-build` would:

- One file per package, such as `helloworld.rs`, for
  `tonic::include_proto!("helloworld")`. Packages can sit in any parent module.
- `greeter_client::GreeterClient` and `greeter_server::{Greeter, GreeterServer}`.
  Handlers use `#[tonic::async_trait]`, and every method is mandatory unless you
  set `generate_default_stubs(true)`.
- `()` for `google.protobuf.Empty` in unary and client-streaming methods. Other
  Google types come from `pbrs::wkt`.
- Imported packages too, except `google/protobuf`.

[Make a Tonic service faster](tonic.md#switch-to-pbrs-messages) shows the whole
change.

<a id="generating-from-a-checked-descriptor-set"></a>

## Build without protoc

Compile the schema once, commit the result, and let every other build read it.
A descriptor set is the compiled form of a `.proto` file and its imports.

```sh
protoc -I proto --include_imports \
  --descriptor_set_out=proto/service.fds proto/service.proto
```

In `build.rs`, name the targets relative to the include directory.

```rust
use pbrs::codegen::{Config, Stubs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Config::new()
        .stubs(Stubs::None)
        .compile_descriptor_set("proto/service.fds", &["service.proto"], &["proto"])?;
    Ok(())
}
```

`compile_descriptor_set` never runs `protoc`. A missing or malformed file fails
the build. Run the command again whenever the schema changes, because nothing
else updates `service.fds`.

Add `--include_source_info` to the command if you want schema comments in the
generated Rust or [source locations](reflection.md#find-the-source-of-a-field)
at runtime.

`pbrs-grpc` and `protobuf-tonic` build from saved descriptor sets too, so
depending on them does not bring `protoc` back. A Rust parser for `.proto`
source [does not exist yet](../rust-frontend.md).

<a id="3-multi-file-protos-and-dependency-handling"></a>
<a id="multi-file-protos-and-dependency-handling"></a>

## Compile several files

List every file whose types your crate owns. An include directory only helps
`protoc` find imports. It does not generate them.

```rust
pbrs::codegen::Config::new().compile_protos(
    &[
        "proto/pkg_a/common.proto",
        "proto/pkg_b/common.proto",
        "proto/pkg_b/service.proto",
    ],
    &["proto"],
)?;
```

Include the generated `mod.rs` once, at the **crate root**. It holds one module
per package. Generated files refer to each other through paths such as
`crate::pkg::a::CommonMsg`, which resolve only from there.

```rust
include!(concat!(env!("OUT_DIR"), "/mod.rs"));
```

There are two other ways to handle an import:

- **Another crate already has the Rust types.** Map the package with
  `.extern_path(".pkg.a", "::other_crate::pkg::a")`.
- **You compile one file and want its imports in the same output.** Use
  `.emit_deps(true)`. With several targets, this can generate a type twice.

The [layout reference](../codegen-layout.md) lists output paths, import rules
and name collisions.

### Shared Google protobuf types

Schemas often import well-known types such as `timestamp.proto`. By default,
they are generated into your crate, once for all your files. You can use the
copies that ship with `pbrs` instead. They need the `conformance` feature,
which is on by default.

```rust
pbrs::codegen::Config::new()
    .extern_path(".google.protobuf", "::pbrs::wkt")
    .compile_protos(&["proto/event.proto"], &["proto"])?;
```

`pbrs::wkt` leaves out compiler schemas such as `descriptor.proto`. If you
import one, see [well-known types](../codegen-layout.md#well-known-types).

### Shared descriptor storage

Each generated file embeds the compiled schema for reflection. For a crate with
many files, `.shared_descriptor_set(true)` stores it once. Include `mod.rs` at
the crate root to use this. See the
[storage rules](../codegen-layout.md#descriptor-storage).

### Generated names and regeneration

Refer to a nested type through its module, as in `parent::Child`. The flat names
inside the generated file can change when the schema grows.

When you upgrade `pbrs`, upgrade the runtime with the generator and generate
again. Newly generated code can call runtime functions that an older `pbrs`
does not have. See [upgrade generated code safely](../codegen-compatibility.md).

<a id="4-standalone-cli-plugin-protoc-gen-pbrs"></a>
<a id="standalone-cli-plugin-protoc-gen-pbrs"></a>

## Use the protoc plugin

Use the plugin if another tool already runs `protoc`, or if you commit the
generated files.

<a id="installation"></a>

Install it from a checkout of this repository.

```sh
cargo install --locked --path . --bin protoc-gen-pbrs
```

<a id="invocation"></a>

Create the output directory, then run `protoc`.

```sh
mkdir -p gen
protoc \
  --pbrs_out=./gen \
  --pbrs_opt=stubs=kernel,emit_deps=true \
  --proto_path=./proto \
  ./proto/service.proto
```

Separate options with commas, or repeat `--pbrs_opt`. Most builder methods have
an option with the same name, such as `emit_json=false`.

## Cargo features

The default features of `pbrs` are `std`, `codegen`, `reflect`, `json`, `text`
and `conformance`. Your application rarely needs all of them.

| Feature | What it adds |
| --- | --- |
| `codegen` | `pbrs::codegen`, for build scripts |
| `reflect` | [Descriptors and `DynamicMessage`](reflection.md) |
| `json`, `text` | [JSON and text format](messages.md#json-and-text-format). Each turns on `reflect`. |
| `conformance` | The bundled types in `pbrs::wkt`. Turns on `json` and `text`. |
| `alloc-only` | [Messages for bare-metal targets](alloc-only.md) |

This setup keeps the generator out of your application and keeps JSON and text.

```toml
[dependencies]
pbrs = { version = "0.3", default-features = false, features = ["json", "text"] }

[build-dependencies]
pbrs = { version = "0.3", default-features = false, features = ["codegen"] }
```

For binary messages alone, turn off all runtime features with
`default-features = false`. Then tell the generator not to emit code that needs
them.

```rust
pbrs::codegen::Config::new()
    .emit_reflection(false)
    .emit_json(false)
    .emit_text(false)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

Turning off default features still uses the standard library. For a target
without one, follow the [bare-metal guide](alloc-only.md).

<a id="safe-generated-defaults"></a>

### Generate code without unsafe blocks

Generated constructors use a small unsafe block to zero a new message. To
include the output in a crate with `#![forbid(unsafe_code)]`, initialize the
fields one by one instead.

```rust
pbrs::codegen::Config::new()
    .safe_message_defaults(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

The accessors and the encoded bytes stay the same. The `pbrs` runtime itself
still contains unsafe code. Encoding an empty message took about 20% longer
with this option in [one release build](../evidence/safe-defaults-20261105/README.md).

<a id="message-storage-and-type-names"></a>
<a id="owned-nested-message-fields"></a>

## Choose how nested messages are stored

By default, parsing checks a nested message and builds it on first read. A
program that forwards a message without reading its children never pays for
them. Reading a child can also build small messages inside it.

| Your application | Setting | Cost |
| --- | --- | --- |
| Reads the root or forwards messages | Default | The first read builds the child. |
| Always reads a few known children | `boxed(path)` | Every parse builds those children. |
| Reads or edits most children | `owned_message_fields(true)` | Every parse builds all children. |

```rust
pbrs::codegen::Config::new()
    .owned_message_fields(true)
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

The accessors are the same in all three modes. Two details differ:

- The setting covers singular message fields. Lists and maps of messages do
  not change. An imported type keeps the mode it was generated with.
- The default mode writes an unread child back exactly as it arrived. The other
  two encode it again, which can change valid but unusual encodings. If you
  need the same bytes, forward the original input buffer.

Which mode is faster depends on how much you read. The
[measurements against Prost](../../tests/proof/owned_messages/README.md) cover
parsing, first reads and encoding separately.

<a id="box-selected-nested-fields"></a>

### Build selected children while parsing

Name the fields to build. Repeat the call to add more. The plugin option is
`boxed=.example.Request.metadata`.

```rust
pbrs::codegen::Config::new()
    .boxed(".example.Request.metadata")
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

For a member of a oneof, include the oneof name, as in `Parent.choice.child`.
For an `optional` field, use `Parent.child`. The full matching rules are under
[selectors](#selectors-and-attributes).

You can also choose the storage of [bytes fields](bytes.md) and
[maps](maps.md).

<a id="message-names-type-urls-and-enum-prefixes"></a>

## Set type and enum names

Generate the `pbrs::Name` trait for messages you pack into
`google.protobuf.Any`. Both settings below are off by default and independent.

```rust
pbrs::codegen::Config::new()
    .enable_type_names()
    .type_name_domain(["."], "types.example")
    .retain_enum_prefix()
    .compile_protos(&["proto/service.proto"], &["proto"])?;
```

**Type names.** For a message `example.Outer.Inner`, this produces:

| Item | Value |
| --- | --- |
| `Name::NAME` | `"Inner"` |
| `Name::PACKAGE` | `"example"` |
| `Name::full_name()` | `"example.Outer.Inner"` |
| `Name::type_url()` | `"types.example/example.Outer.Inner"` |

Without a matching `type_name_domain`, the URL starts with the slash. The most
specific rule wins: exact name, then suffix, then package or parent, then `.`.
Calling `type_name_domain` alone does not generate the trait.

The bundled types in `pbrs::wkt` already implement `Name` with the domain
`type.googleapis.com`. [Pack a message in Any](messages.md#pack-a-message-in-any)
shows how to use it.

**Enum prefixes.** `retain_enum_prefix()` turns `STATE_READY` into
`State::StateReady` instead of `State::Ready`.

The plugin takes the same settings.

```sh
--pbrs_opt=enable_type_names=true,retain_enum_prefix=true,type_name_domain=.=types.example
```

<a id="parity-with-tonic-build-and-prost-build"></a>

## Port a Prost or Tonic build

Most `prost-build` and `tonic-build` settings have a counterpart on
`pbrs::codegen::Config`.

| Prost or Tonic | pbrs |
| --- | --- |
| `compile_protos` | The same |
| `compile_fds` | `compile_descriptor_set(path, targets, includes)` |
| `out_dir`, `protoc_arg`, `include_file` | The same. The default module file is `mod.rs`. |
| `file_descriptor_set_path` | The same. It writes an additional copy. |
| `extern_path`, `codec_path` | The same |
| `build_client`, `build_server`, `build_transport` | The same |
| `generate_default_stubs`, `use_arc_self` | The same. Default stubs are on unless you use [`tonic_prost_layout`](#keep-the-layout-of-tonic-prost-build). |
| `boxed`, `bytes`, `btree_map` | The same names. See [nested messages](#build-selected-children-while-parsing), [bytes](bytes.md) and [maps](maps.md). |
| `type_attribute`, `field_attribute` and the others | [The same](#selectors-and-attributes) |
| `disable_comments(paths)` | `disable_comments_for(paths)` |
| `skip_debug(paths)` | `skip_debug_for(paths)` |
| `emit_rerun_if_changed` | The same |

These have no counterpart: `service_generator`, `default_package_filename`,
`format` and RPC path overrides. Output files are named after input files, also
for schemas without a package. With `tonic_prost_layout` they are named after
packages, as in Prost.

The [parity tests](../../tests/proof/codegen_parity/README.md) compare the
selectors and settings with `prost-build`.

### Selectors and attributes

Settings that take a path match protobuf names, not Rust names.

| Selector | Matches |
| --- | --- |
| `.` | Everything |
| `.pkg.Msg` | That name and everything inside it |
| `Msg.field` | Any name that ends with it, in any package |

Only whole parts match, so `field` does not match `other_field`.

Attribute methods add Rust attributes to what they match:

- `type_attribute` covers messages and enums. `message_attribute` and
  `enum_attribute` cover one kind.
- `field_attribute` applies to private storage fields. For a member of a oneof,
  use the member's own name. Messages have no field for the oneof itself.
- `client_attribute` and `server_attribute` cover the client and server structs
  of a service. `trait_attribute` covers the trait in Tonic stubs. All three
  match service names.
- `client_mod_attribute` and `server_mod_attribute` cover the `greeter_client`
  and `greeter_server` modules of `tonic_prost_layout`. They match the package or
  the service. Without that layout there are no modules, so the attribute goes
  on the struct.

With the plugin, write `--pbrs_opt=type_attribute=.pkg.Type=#[...]`. The plugin
splits options at commas. If an attribute contains one, encode the path and the
attribute as hexadecimal UTF-8 and add `_hex` to the option name. This applies
`#[doc = "λ, 雪"]` to every type:

```sh
--pbrs_opt=type_attribute_hex=2e=235b646f63203d2022cebb2c20e99baa225d
```

### Comments and Debug

`disable_comments_for` and `skip_debug_for` each take a list of selectors. A new
call replaces the previous list. With the plugin, repeat the option once per
selector.

- `disable_comments_for([".pkg.Internal"])` drops matching schema comments.
  `disable_comments(true)` drops all of them. The plugin copies schema
  comments by default. A build script does so only with
  `include_source_info(true)`.
- `skip_debug_for([".pkg.Internal"])` leaves out the `Debug` implementation of
  matching messages and enums. `skip_debug(true)` does so for every message.
  Every message must implement `Debug`, so write your own for each one.

<a id="5-writing-a-service-without-codegen"></a>
<a id="manual-service"></a>
<a id="writing-a-service-without-codegen"></a>

## Write a service without generated stubs

Implement `Service` yourself when you need custom routing. This service answers
`/echo.Echo/Echo` with messages that ship with `pbrs-grpc`.

```rust
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Request, Response, Rpc, Service};

#[derive(Clone)]
struct RawEchoService;

impl Service for RawEchoService {
    const NAME: &'static str = "echo.Echo";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Echo" => {
                rpc.unary(|req: Request<HelloRequest>| async move {
                    let mut reply = HelloReply::new();
                    reply.set_message(req.get_ref().name());
                    Ok(Response::new(reply))
                })
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}
```

Request and response types must implement `CodecMessage`. Generated messages
do. A plain `Vec<u8>` does not.

<a id="repeated-fields"></a>
<a id="append-repeated-values"></a>
<a id="match-on-a-oneof"></a>
<a id="extensions-and-reflection"></a>
<a id="read-and-write-typed-extensions"></a>
<a id="read-and-edit-a-message-with-runtime-descriptors"></a>
<a id="descriptor-sharing-and-lazy-loading"></a>
<a id="read-and-append-a-repeated-extension"></a>
<a id="find-the-source-of-a-field"></a>

## Next steps

- [Use generated messages](messages.md): fields, [lists](messages.md#lists) and
  [oneofs](messages.md#oneofs).
- [Use extensions and runtime schemas](reflection.md):
  [typed extensions](reflection.md#typed-extensions) and
  [dynamic messages](reflection.md#dynamic-messages).
- [Build a service with pbrs-grpc](first-service.md) or
  [use the messages with Tonic](tonic.md#switch-to-pbrs-messages).
- [Look up output paths and name rules](../codegen-layout.md).
