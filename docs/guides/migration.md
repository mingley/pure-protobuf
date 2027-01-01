# Migrate to pbrs and pbrs-grpc

This page shows what changes in your code when you move from Prost, from
Google's `protobuf` crate, or from Tonic. The wire format stays the same, so
you can move one service at a time.

**On this page**

- [From Prost](#from-prost)
- [From Google's protobuf crate](#from-googles-protobuf-crate)
- [From Tonic to pbrs-grpc](#from-tonic-to-pbrs-grpc)
- [Behavior that differs from Tonic](#behavior-differences-from-tonic-014)

<a id="2-using-pbrs-with-existing-tonic-services"></a>
<a id="keep-an-existing-tonic-prost-build-pipeline"></a>

If you want to keep Tonic, follow [Make a Tonic service faster](tonic.md)
instead. You can keep your Prost messages and only
[change the build](tonic.md#keep-your-prost-messages), or
[switch to pbrs messages](tonic.md#switch-to-pbrs-messages) with your service
code unchanged.

<a id="1-migrating-from-prost"></a>
<a id="4-summary-of-code-generation-differences"></a>

## From Prost

### Change the build script

Replace `prost-build` with `pbrs::codegen`. Both use `protoc`.

```toml
[dependencies]
pbrs = "0.3"

[build-dependencies]
pbrs = "0.3"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
```

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .stubs(pbrs::codegen::Stubs::None)
        .compile_protos(&["proto/greeter.proto"], &["proto"])?;
    Ok(())
}
```

`Stubs::None` generates messages only. Without it, the generator also writes
`pbrs-grpc` services. The output file is named after the `.proto` file, not
after the package as in Prost:

```rust
include!(concat!(env!("OUT_DIR"), "/greeter.rs"));
```

For files named after the package, set
[`tonic_prost_layout(true)`](codegen.md#keep-the-layout-of-tonic-prost-build). It
also selects Tonic services, so use it when you keep Tonic.

The [code generation guide](codegen.md) covers imports and other options.
Well-known types such as `Timestamp` are in `pbrs::wkt`, so you do not need a
separate `prost-types`.

<a id="trait-comparison"></a>
<a id="code-migration-example"></a>

### Change the code that uses messages

Prost messages have public fields. pbrs messages have accessor methods.

```rust
use pbrs::prelude::*;

let mut reply = HelloReply::new();
reply.set_message("hi");
reply.detail_mut().set_level(3);
reply.tags_mut().push("blue");

let bytes = reply.serialize()?;
let reply = HelloReply::parse(&bytes)?;
assert_eq!(reply.message(), "hi");
assert_eq!(reply.detail().level(), 3);
```

| Task | Prost | pbrs |
| --- | --- | --- |
| Decode | `M::decode(bytes)?` | `M::parse(&bytes)?` |
| Encode | `m.encode_to_vec()` | `m.serialize()?` |
| Read a string | `&m.name` | `m.name()` |
| Set a field | `m.name = "a".into()` | `m.set_name("a")` |
| Read an `optional` number | `m.code` | `m.code_opt()` |
| Check a child message | `m.detail.is_some()` | `m.has_detail()` |
| Edit a child message | `m.detail.get_or_insert_default()` | `m.detail_mut()` |
| Append to a list | `m.tags.push(..)` | `m.tags_mut().push(..)` |
| Merge encoded bytes | `m.merge(bytes)?` | `m.merge_from_bytes(&bytes)?` |
| Match on a oneof | `match m.result` | `match m.result()` |

To build a message in one expression, use the `proto!` macro:

```rust
let reply = proto!(HelloReply { message: "hi", code: 7 });
```

Generated types implement `Parse`, `Serialize` and `pbrs::Message`. They do
not implement `prost::Message`, so a library that asks for that trait needs a
conversion. `protobuf-tonic` has
[functions for both directions](tonic.md#convert-between-the-two).

### Know what decodes differently

- **Required fields.** pbrs rejects a proto2 message with a missing required
  field. Prost accepts it.
- **Wrong wire types.** When a known field arrives with the wrong wire type,
  pbrs keeps it as an unknown field. Prost returns an error.
- **Unknown fields.** pbrs keeps them and writes them back.
- **Lifetimes.** Parsed strings and bytes can
  [share the input buffer](../design.md#parsing-and-buffer-ownership). A small
  value can keep a large buffer alive.

<a id="how-do-i-merge-two-messages"></a>

### Merge two messages

Use `merge_from` when you already have a second message. `as_view()` borrows
it, so you can keep using it.

```rust
use pbrs::prelude::*;
use pbrs::wkt::Timestamp;

let mut current = Timestamp::new();
current.set_nanos(42);
let mut update = Timestamp::new();
update.set_seconds(300);

current.merge_from(update.as_view());
assert_eq!((current.seconds(), current.nanos()), (300, 42));
```

`nanos` stays at 42 because it has
[implicit presence](https://protobuf.dev/programming-guides/field_presence/).
A zero in `update` means "not set". To reset the value, call
`current.set_nanos(0)`. With `merge_from_bytes`, a zero that is written in the
bytes does overwrite the value.

<a id="serialized-byte-order"></a>

### Do not compare serialized bytes

pbrs and Prost can write the same message as different bytes. Both decoders
accept both forms. For example, take a `oneof` with fields 1 and 7, and an
ordinary field 4. With fields 7 and 4 set:

| Encoder | Field order | Hex |
| --- | --- | --- |
| pbrs, protoc 35.1 | 4, 7 | `20 02 38 03` |
| Prost 0.14.4 | 7, 4 | `38 03 20 02` |

pbrs writes known fields by ascending number, then unknown fields in the order
they arrived. Prost puts a `oneof` at the position of its lowest number.
[Run this example](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/writer-prefix-20261212/README.md#oneof-order).

Before you switch, invalidate caches, fingerprints and golden files that
depend on serialized bytes. Do the same when you regenerate old bindings, and
do not rely on the order of map entries.
[Protobuf does not fix the byte order](https://protobuf.dev/programming-guides/encoding/#field-order).

<a id="3-migrating-from-google-upb-protobuf-4x-crate"></a>

## From Google's protobuf crate

Google's `protobuf` 4.x crate wraps a C library and needs a C compiler. pbrs
is written in Rust and builds with Cargo alone. `protoc` is still needed to
compile `.proto` files.

pbrs bindings follow the same Rust API: accessors, views, `proto!`, and the
`Parse` and `Serialize` traits. Google's own
[API test suites](../../v4_parity/README.md) compile against them without
edits. To keep your `use protobuf::...` lines, rename the dependency. Use the
same name in both tables:

```toml
[dependencies]
protobuf = { package = "pbrs", version = "0.3" }

[build-dependencies]
protobuf = { package = "pbrs", version = "0.3" }
```

Then generate the messages with that name:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    protobuf::codegen::Config::new()
        .runtime_crate("protobuf")
        .stubs(protobuf::codegen::Stubs::None)
        .compile_protos(&["proto/greeter.proto"], &["proto"])?;
    Ok(())
}
```

Three things differ:

- pbrs does not provide the upb C interface, arenas or raw pointers.
- A crate that depends on Google's `protobuf` crate cannot accept pbrs types.
- Extensions have typed constants, which Google's generator does not emit for
  Rust. See [typed extensions](reflection.md#typed-extensions).

If you must keep the output of Google's own generator, pbrs has an
[experimental runtime for it](../upb.md). It needs an extra build step.

<a id="tonic-shaped-api-over-the-native-transport"></a>

## From Tonic to pbrs-grpc

`pbrs-grpc` replaces Tonic's server, channel and stubs. Pick a route by how
much code you want to change:

| Route | Handlers | Messages |
| --- | --- | --- |
| [Tonic-shaped stubs](#keep-tonic-shaped-handlers) | Almost unchanged | pbrs |
| [Prost messages](#keep-your-prost-messages) | Small changes | Unchanged |
| [Default stubs](first-service.md) | Rewritten | pbrs |
| [Native service inside Tonic](#mount-a-native-service-in-a-tonic-transport) | Rewritten | pbrs |

The [example ports](../../examples/tonic-ports/README.md) show Tonic's public
examples on the first two routes.

### Keep Tonic-shaped handlers

Turn on `tonic_compat` in `build.rs`:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .tonic_compat(true)
        .compile_protos(&["proto/greeter.proto"], &["proto"])?;
    Ok(())
}
```

Handlers keep their signatures and use types from `pbrs_grpc::compat`:

```rust
use pbrs_grpc::compat::{Request, Response, Status};

struct MyGreeter;

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut reply = HelloReply::new();
        reply.set_message(format!("Hello, {}!", request.get_ref().name()));
        Ok(Response::new(reply))
    }
}
```

Then make these changes:

| Tonic | With `tonic_compat` |
| --- | --- |
| `use tonic::{Request, Response, Status}` | `use pbrs_grpc::compat::{Request, Response, Status}` |
| `#[tonic::async_trait]` | Remove it |
| `tonic::Streaming<T>` | `pbrs_grpc::compat::Streaming<T>` |
| `Server::builder().add_service(s).serve(addr)` | `GreeterServer::new(handler).serve(addr)` |
| `GreeterClient::connect("http://host:port")` | `GreeterClient::connect("host:port")` |

Client methods accept a plain message or a `Request`, and any `Stream` for
uploads. A handler can return any `Stream` of `Result<T, Status>`. Generated
types are not split into `greeter_server` and `greeter_client` modules.

### Keep your Prost messages

Enable the `prost` feature and generate the stubs from a descriptor set:

```toml
[dependencies]
pbrs-grpc = { version = "0.2", features = ["prost"] }
prost = "0.14"

[build-dependencies]
pbrs = "0.3"
prost-build = "0.14"
```

```rust
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    let descriptors = out.join("greeter.fds");
    prost_build::Config::new()
        .file_descriptor_set_path(&descriptors)
        .compile_protos(&["proto/greeter.proto"], &["proto"])?;
    pbrs::codegen::prost_stubs::compile_descriptor_set(&descriptors, &["greeter.proto"], &out)?;
    Ok(())
}
```

Include both files in one module. Prost names its file after the package,
which is `hello` here. pbrs names the stubs after the `.proto` file.

```rust
include!(concat!(env!("OUT_DIR"), "/hello.rs"));
include!(concat!(env!("OUT_DIR"), "/greeter.pbrs_grpc.rs"));
```

These stubs have no `connect` or `serve` of their own. Start them through
`Channel` and `Server`:

```rust
let server = pbrs_grpc::Server::new(GreeterServer::new(MyGreeter)).serve(addr);
let client = GreeterClient::new(pbrs_grpc::Channel::connect("127.0.0.1:50051").await?);
```

<a id="mount-a-native-service-in-a-tonic-transport"></a>

### Mount a native service in a Tonic transport

You can write a service for `pbrs-grpc` and still serve it with Tonic. This
helps when a framework requires Tonic's service types or connection info.
Enable the `tonic` feature, which needs Rust 1.88:

```toml
pbrs-grpc = { version = "0.2", features = ["tonic"] }
```

```rust
use pbrs_grpc::tower_server::TonicServiceExt;

let service = GreeterServer::new(handler).into_tonic_service();
tonic::transport::Server::builder()
    .add_service(service)
    .serve(address)
    .await?;
```

Tonic owns the connection here, so its `TcpConnectInfo` is in the request
extensions. `TlsConnectInfo` is there too when Tonic serves TLS. On the
`pbrs-grpc` transport, connection info uses that crate's own types.

<a id="endpoint-style-dialing"></a>

### Dial like Tonic

`Channel::connect` takes `host:port` and rejects a URL. Use
`pbrs_grpc::Endpoint` when your code has URLs.

| Tonic | pbrs-grpc |
| --- | --- |
| `Endpoint::from_shared(url)?.connect().await?` | The same call. `https` uses the bundled public roots. |
| `endpoint.connect_with_connector(c)` | The same name. The closure returns an open connection or a `Status`. |
| `Channel::balance_list(endpoints)` | `Endpoint::balance_list(endpoints, ChannelConfig::new()).await?` |
| `Channel::balance_channel(n)` | `Endpoint::balance_channel(rx, ChannelConfig::new()).await?` |

Endpoints keep their `tls_config`. Timeouts, windows and other connection
settings go into the shared `ChannelConfig`, and an endpoint that has its own
is rejected. `rx` is a Tokio `watch` receiver of the complete endpoint list,
not a stream of changes. `Endpoint::balance_keyed` takes single changes. To
follow DNS, use `Channel::connect_uri` or `Channel::connect_tls_uri` with a
[resolver](../resolver-contract.md).

<a id="tower-middleware-parity"></a>

### Move your middleware

[Interceptors](interceptors.md) cover authentication, metadata and response
hooks without Tower. The `tower` feature adds Tower services for both sides:

```toml
pbrs-grpc = { version = "0.2", features = ["tower"] }
```

| Tonic | pbrs-grpc |
| --- | --- |
| `Server::builder().layer(l)` | `Router::new().layer(l)` |
| `ServiceBuilder::new().layer(l).service(GreeterServer::new(x))` | `GreeterServer::new(x).layer(l)` with `ServiceExt` in scope |
| `trace_fn` | `Router::trace_fn` |
| `concurrency_limit_per_connection(n)` | `ServerConfig::max_concurrent_streams(n)` |
| `load_shed(true)` | `ServerConfig::max_concurrent_rpcs(n)` |
| `Server::timeout(d)` | `ServerConfig::timeout(d)` |
| `Endpoint::concurrency_limit(n)` | `ChannelConfig::max_concurrent_rpcs(n)` |
| `Endpoint::rate_limit`, `buffer_size` | A Tower layer on `Channel::tower_unary` and its siblings |

Three details matter:

- A server layer handles an `http::Request<pbrs_grpc::RequestBody>`. Make the
  body type a parameter if your layer names Tonic's.
- `max_concurrent_rpcs` rejects extra calls with `RESOURCE_EXHAUSTED`. Tonic's
  limits queue them.
- On streaming calls, the Tower future ends when response headers arrive. A
  Tower timeout or permit does not cover the rest of the stream. Set
  `Request::set_timeout` for that.

The [settings table](comparison.md#porting-connection-and-call-settings) lists
the closest API for other Tonic and gRPC-Go options.

<a id="behavior-differences-from-tonic-014"></a>

## Behavior that differs from Tonic

Check code that branches on status codes. This table compares `pbrs-grpc` with
Tonic 0.14.6.

| Behavior | pbrs-grpc | Tonic |
| --- | --- | --- |
| Inbound message exceeds the decoding limit | `RESOURCE_EXHAUSTED` | **`OUT_OF_RANGE`** |
| Outbound message exceeds the encoding/response decoding limit | `RESOURCE_EXHAUSTED` | **`OUT_OF_RANGE`** or `INTERNAL` |
| Client timeout | `DEADLINE_EXCEEDED` | **`CANCELLED`**, "Timeout expired" |
| Explicit client cancellation | `CallHandle::cancel` gives `CANCELLED` | Drop the future |
| Empty or missing unary request message | Empty is valid, missing is `INTERNAL` | The same |
| Trailers-only error | Read from the first headers | The same |
| Metadata key normalization | Uppercase keys become lowercase | Lowercase on the wire |
| `grpc-message` encoding | Percent-encoded | The same |
| Keepalive and GOAWAY | Finishes open calls, reconnects for new ones | The same |

No compatibility switch is needed for the rows that match, and there is none
for the rows that differ. Update code that checks for `OUT_OF_RANGE` or
`CANCELLED`. Tonic reports `INTERNAL` when its own client refuses to send a
message that is too large.

- **Retries.** After a GOAWAY or a lost connection, `pbrs-grpc` may resend a
  unary or server-streaming request once, and only with proof that the server
  did not process it. It never replays a call after the response started.
- **Metadata.** Reserved names and wrongly suffixed `-bin` keys return
  `INVALID_ARGUMENT`.
- **Streams.** Unary and server-streaming requests need exactly one message.
  Client-streaming and bidirectional requests may have none.

<details>
<summary>Tests that check the pbrs-grpc column</summary>

- `message_size::server_oversize_decode_is_resource_exhausted`
- `message_size::server_oversize_encode_is_resource_exhausted`
- `message_size::channel_oversize_outbound_is_resource_exhausted`
- `retry_safety::request_send_window_stall_obeys_deadline_for_both_single_request_shapes`
- `retry_safety::request_send_window_stall_obeys_cancellation`
- `hostile::a_missing_unary_message_is_rejected_but_a_framed_empty_message_is_valid`
- `retry_safety::trailers_only_rejection_survives_early_request_body_reset`
- `tonic_behavior::metadata_keys_follow_lowercase_http2_rules`
- `hostile::regression_bad_metadata_encodings_safely_rejected`
- `tls::h2c_keepalive_still_serves`
- `retry_safety::scenario_c_unary_response_headers_committed_no_retry_on_stream_error`

They are in [`pbrs-grpc/tests`](../../pbrs-grpc/tests).

</details>

<a id="tonic-public-example-ports"></a>

## Next steps

- [Compare features and settings](comparison.md)
- [Generate and use messages](codegen.md)
- [Prepare a service for production](production-service.md)
- [See how each Tonic example was ported](../parity.md#tonic-example-ports)
