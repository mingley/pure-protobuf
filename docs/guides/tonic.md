# Use pbrs messages with Tonic

Replace the Prost messages in a Tonic 0.14 service with pbrs messages. Your
transport, routing, middleware and TLS setup stay the same, and so do the
bytes that peers accept.

You need Rust 1.88 or later and `protoc` on your `PATH`. Older Tonic releases
are unsupported.

**On this page**

- [Swap the messages](#swap-the-messages)
- [Update field access](#update-field-access)
- [Streaming](#streaming)
- [Limits and compression](#limits-and-compression)
- [Move one package at a time](#move-one-package-at-a-time)
- [Generate everything with pbrs](#generate-everything-with-pbrs)
- [What does not carry over](#what-does-not-carry-over)
- [What to expect from performance](#what-to-expect-from-performance)

## Swap the messages

The example is a small order service with one unary and one streaming method.
Its schema in `proto/orders.proto` does not change.

```protobuf file=proto/orders.proto
syntax = "proto3";
package orders.v1;

service Orders {
  rpc GetOrder (GetOrderRequest) returns (Order);
  rpc WatchOrder (GetOrderRequest) returns (stream Order);
}

message GetOrderRequest { string id = 1; }

message Order {
  string id = 1;
  State state = 2;
  repeated Item items = 3;
  Address ship_to = 4;
}

message Item {
  string sku = 1;
  uint32 quantity = 2;
}

message Address { string city = 1; }

enum State {
  STATE_UNSPECIFIED = 0;
  STATE_PENDING = 1;
  STATE_PAID = 2;
}
```

### Dependencies

`pbrs` replaces `prost`. `protobuf-tonic` replaces `tonic-prost` and supplies
the codec. Keep `prost` if other code still uses it.

```diff file=Cargo.toml
 [dependencies]
-prost = "0.14"
-tonic-prost = "0.14"
+pbrs = "0.3"
+protobuf-tonic = "0.2"
 tonic = "0.14"
 tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }
 tokio-stream = "0.1"
 
 [build-dependencies]
+pbrs = "0.3"
 tonic-prost-build = "0.14"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
protobuf-tonic = { git = "https://github.com/mingley/pure-protobuf" }
```

### Build script

pbrs generates the messages. `tonic-prost-build` keeps generating the client
and server, with two new settings. `codec_path` selects the pbrs codec, and
`extern_path` says where the messages live.

```diff file=build.rs
 fn main() -> Result<(), Box<dyn std::error::Error>> {
+    pbrs::codegen::Config::new()
+        .stubs(pbrs::codegen::Stubs::None)
+        .compile_protos(&["proto/orders.proto"], &["proto"])?;
     tonic_prost_build::configure()
+        .codec_path("::protobuf_tonic::ProtobufCodec")
+        .extern_path(".orders.v1", "crate::pb")
         .compile_protos(&["proto/orders.proto"], &["proto"])?;
     Ok(())
 }
```

pbrs names its output after the file, here `orders.rs`. Prost names its output
after the package, here `orders.v1.rs`. If yours match, as in
`helloworld.proto` with `package helloworld`, give pbrs its own directory with
`.out_dir(...)`.

### Application code

One new `include!` puts the messages in the module that already holds the
service. Imports, handler signatures and the client stay as they were. Only
the lines that build or read a message change.

This is all of `src/main.rs`. It starts a server and calls it.

```diff file=src/main.rs
+use pbrs::proto;
 use tokio_stream::{Iter, StreamExt};
 use tonic::transport::Server;
 use tonic::{Request, Response, Status};
 
 use pb::orders_client::OrdersClient;
 use pb::orders_server::{Orders, OrdersServer};
 use pb::{Address, GetOrderRequest, Item, Order, State};
 
 mod pb {
+    include!(concat!(env!("OUT_DIR"), "/orders.rs"));
     tonic::include_proto!("orders.v1");
 }
 
 fn tea(id: &str, state: State) -> Order {
-    Order {
-        id: id.to_owned(),
-        state: state.into(),
-        items: vec![Item { sku: "tea".to_owned(), quantity: 2 }],
-        ship_to: Some(Address { city: "Lisbon".to_owned() }),
-        ..Default::default()
-    }
+    proto!(Order {
+        id: id,
+        state: state,
+        items: [Item { sku: "tea", quantity: 2 }],
+        ship_to: Address { city: "Lisbon" },
+    })
 }
 
 struct Store;
 
 #[tonic::async_trait]
 impl Orders for Store {
     async fn get_order(
         &self,
         request: Request<GetOrderRequest>,
     ) -> Result<Response<Order>, Status> {
         let request = request.into_inner();
-        if request.id.is_empty() {
+        if request.id().is_empty() {
             return Err(Status::invalid_argument("id is required"));
         }
-        Ok(Response::new(tea(&request.id, State::Paid)))
+        let id = request.id().to_str().map_err(|e| Status::invalid_argument(e.to_string()))?;
+        Ok(Response::new(tea(id, State::Paid)))
     }
 
     type WatchOrderStream = Iter<std::vec::IntoIter<Result<Order, Status>>>;
 
     async fn watch_order(
         &self,
         request: Request<GetOrderRequest>,
     ) -> Result<Response<Self::WatchOrderStream>, Status> {
-        let id = request.into_inner().id;
+        let id = request.into_inner().id().to_string();
         let updates = vec![Ok(tea(&id, State::Pending)), Ok(tea(&id, State::Paid))];
         Ok(Response::new(tokio_stream::iter(updates)))
     }
 }
 
 #[tokio::main]
 async fn main() -> Result<(), Box<dyn std::error::Error>> {
     let addr = "127.0.0.1:50051".parse()?;
     tokio::spawn(Server::builder().add_service(OrdersServer::new(Store)).serve(addr));
 
     let mut client = loop {
         match OrdersClient::connect("http://127.0.0.1:50051").await {
             Ok(client) => break client,
             Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
         }
     };
 
-    let request = GetOrderRequest { id: "A-1".to_owned() };
+    let request = proto!(GetOrderRequest { id: "A-1" });
     let order = client.get_order(request.clone()).await?.into_inner();
-    if let Some(address) = &order.ship_to {
-        println!("{} ships to {}", order.id, address.city);
+    if let Some(address) = order.ship_to_opt() {
+        println!("{} ships to {}", order.id(), address.city());
     }
-    for item in &order.items {
-        println!("{} x {}", item.quantity, item.sku);
+    for item in order.items() {
+        println!("{} x {}", item.quantity(), item.sku());
     }
 
     let mut updates = client.watch_order(request).await?.into_inner();
     while let Some(update) = updates.next().await {
         println!("{:?}", update?.state());
     }
     Ok(())
 }
```

Both versions print the order and then its two states.

## Update field access

Fields become methods. [`proto!`](https://docs.rs/pbrs/latest/pbrs/macro.proto.html)
builds a message with the syntax of a struct literal. You can leave out any
field, so `..Default::default()` goes away.

| Task | Prost | pbrs |
| --- | --- | --- |
| Read a number | `item.quantity` | `item.quantity()` |
| Read a string | `&order.id` | `order.id().to_str()?` |
| Read an enum | `order.state()` | `order.state()` |
| Read a message | `order.ship_to.as_ref()` | `order.ship_to_opt()` |
| Read a list | `&order.items` | `order.items()` |
| Set a field | `order.id = id` | `order.set_id(id)` |
| Append to a list | `order.items.push(item)` | `order.items_mut().push(item)` |
| Decode bytes | `Order::decode(bytes)?` | `Order::parse(&bytes)?` |
| Encode bytes | `order.encode_to_vec()` | `order.serialize()?` |

Three differences come up often:

- **Strings are `ProtoStr`.** You can print one or compare it with a `&str`
  directly. Call `to_str()` for a `&str` or `to_string()` for an owned copy.
- **Getters borrow.** You cannot move a field out of a message. Copy the value
  if it must outlive the request.
- **Enums and oneofs need a `_` arm** when you match on them.

[Use generated messages](messages.md) covers every field type.

## Streaming

Streaming handlers keep their associated stream type and `tonic::Streaming<T>`
input. The unmodified `watch_order` signature above is an example. Clients
read replies as before, and uploads take the same streams.

## Limits and compression

Set these on the generated client and server, exactly as with Prost messages.
Tonic's defaults still apply: 4 MiB for a decoded message and no limit when
encoding. Compression needs a Tonic feature such as `gzip`, which
`protobuf-tonic` turns on.

```rust recipe=limits
use tonic::codec::CompressionEncoding::Gzip;
use tonic::transport::Channel;

const LIMIT: usize = 8 * 1024 * 1024;

fn server() -> OrdersServer<Store> {
    OrdersServer::new(Store)
        .max_decoding_message_size(LIMIT)
        .max_encoding_message_size(LIMIT)
        .accept_compressed(Gzip)
        .send_compressed(Gzip)
}

fn client(channel: Channel) -> OrdersClient<Channel> {
    OrdersClient::new(channel)
        .max_decoding_message_size(LIMIT)
        .accept_compressed(Gzip)
        .send_compressed(Gzip)
}
```

## Move one package at a time

A process can serve Prost and pbrs messages side by side, on one Tonic server
and one port. Clients and servers can also move separately, because both
libraries read each other's bytes.

`codec_path` applies to a whole `tonic-prost-build` run, so do one run for each
group. Every request and response type in a pbrs run must be a pbrs type.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Still on Prost.
    tonic_prost_build::configure()
        .compile_protos(&["proto/billing.proto"], &["proto"])?;

    // Moved to pbrs.
    pbrs::codegen::Config::new()
        .stubs(pbrs::codegen::Stubs::None)
        .compile_protos(&["proto/orders.proto"], &["proto"])?;
    tonic_prost_build::configure()
        .codec_path("::protobuf_tonic::ProtobufCodec")
        .extern_path(".orders.v1", "crate::pb")
        .compile_protos(&["proto/orders.proto"], &["proto"])?;
    Ok(())
}
```

Keep `prost` and `tonic-prost` in `Cargo.toml` until the last package moves.

### Imported packages

Add an `extern_path` for each package whose types the services use. For
methods that take or return a Google type such as `Empty`, add the last
two settings here to the pbrs run.

```rust
let services = tonic_prost_build::configure()
    .codec_path("::protobuf_tonic::ProtobufCodec")
    .extern_path(".orders.v1", "crate::pb")
    .compile_well_known_types(true)
    .extern_path(".google.protobuf", "::pbrs::wkt");
```

### Convert between the two

Convert at the boundary when one part of a program has moved and another has
not. The two message types must have compatible schemas. Here `legacy::Address`
is the Prost type.

```rust recipe=convert
use protobuf_tonic::{ConversionError, pbrs_to_prost, prost_to_pbrs};

fn upgrade(address: &legacy::Address) -> Result<pb::Address, ConversionError> {
    prost_to_pbrs(address)
}

fn downgrade(address: &pb::Address) -> Result<legacy::Address, ConversionError> {
    pbrs_to_prost(address)
}
```

Each call encodes one message and decodes the other, so keep conversions out
of hot paths.

## Generate everything with pbrs

You can drop `tonic-prost-build` and let pbrs generate the Tonic client and
server too. This suits new services. The
[protobuf-tonic README](../../protobuf-tonic/README.md) has a complete one.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .compile_protos(&["proto/orders.proto"], &["proto"])?;
    Ok(())
}
```

Add `http = "1"` to your dependencies, and `tokio-stream = "0.1"` for
streaming methods. Existing code then needs a few more edits:

| `tonic-prost-build` | pbrs stubs |
| --- | --- |
| `orders_server::{Orders, OrdersServer}` | `Orders` and `OrdersServer` beside the messages |
| `#[tonic::async_trait]` on the handler | Remove it |
| `OrdersClient::connect(url)` | Connect a `Channel`, then `OrdersClient::new(channel)` |
| `client.get_order(message)` | `client.get_order(Request::new(message))` |
| `client.upload(stream)` | `client.upload(Request::new(stream))` |

## What does not carry over

- **`prost::Message` bounds.** pbrs messages implement `Parse` and `Serialize`
  instead. Code that requires `prost::Message` needs a
  [conversion](#convert-between-the-two). Services that bring their own
  messages, such as `tonic-health` and `tonic-reflection`, keep working.
- **Message options in `tonic-prost-build`.** Settings such as `bytes`,
  `btree_map` and `type_attribute` no longer reach your messages. Set the
  [matching pbrs option](codegen.md#port-a-prost-or-tonic-build).
  Attributes that rely on field types need a check, because fields are private.
- **Exact bytes.** Both encoders produce valid protobuf, but field order can
  differ. Refresh caches, signatures and golden files
  [keyed on encoded bytes](migration.md#serialized-byte-order).
- **A few decoding rules.** pbrs keeps unknown fields and rejects a proto2
  message with a missing required field. See
  [what decodes differently](migration.md#know-what-decodes-differently).

## What to expect from performance

Only the message work changes, because Tonic still runs the transport.

In [codec tests from December 31, 2026](../benchmarks/protobuf.md), pbrs
parsed and read 35 of 36 inputs faster than Prost 0.14.4. It trailed Prost on 9
of 22 inputs when building a message and encoding it once, mostly small
messages and lists of byte strings.

No current study compares the two on the same Tonic server. An
[earlier one](../plan/adoption/README.md#where-we-stand) from September 29, 2026,
before the decoder work, found that pbrs messages cost 10% to 60% more instructions per call when handlers
read every field. Measure with your own messages before you decide.

## Next steps

- [Use generated messages](messages.md) for lists, maps, oneofs and presence.
- [Set up code generation](codegen.md) for imports, options and builds without `protoc`.
- [Build a service with pbrs-grpc](first-service.md) to replace the transport as well.
- [Read the benchmarks](../benchmarks/README.md), including the cases pbrs loses.
