# Make a Tonic service faster

Speed up the messages in a Tonic 0.14 service and keep everything else. Your
transport, routing, middleware and TLS setup stay the same, and so do the
bytes that peers accept.

There are two ways, and you can start with the first and move on later:

| | [Keep your Prost messages](#keep-your-prost-messages) | [Switch to pbrs messages](#switch-to-pbrs-messages) |
| --- | --- | --- |
| **You change** | The dependencies and one name in `build.rs` | Those, and each line that builds or reads a message |
| **Your code sees** | The same Prost structs | Messages with accessor methods |
| **Choose it for** | A gain without touching application code | The largest gain on calls that carry many records |

<!-- charts.py tonic-summary -->
Replies with 100 records ran at 1.36× the speed of Tonic's own Prost codec when only
the codec changed, and at 1.86× with pbrs messages. Tiny calls were level,
because the transport does nearly all of their work.
<!-- end -->
[See every kind of call](#what-to-expect-from-performance).

You need Rust 1.88 or later and `protoc` on your `PATH`. Older Tonic releases
are unsupported.

**On this page**

- [Keep your Prost messages](#keep-your-prost-messages)
- [Switch to pbrs messages](#switch-to-pbrs-messages)
- [Update field access](#update-field-access)
- [Limits and compression](#limits-and-compression)
- [Move one package at a time](#move-one-package-at-a-time)
- [What does not carry over](#what-does-not-carry-over)
- [What to expect from performance](#what-to-expect-from-performance)

## Keep your Prost messages

`protobuf-tonic-build` is `tonic-prost-build` with a faster codec. It generates
the same structs and takes the same options.

Change the dependencies:

```diff file=keep/Cargo.toml
 [dependencies]
 prost = "0.14"
-tonic-prost = "0.14"
+protobuf-tonic = "0.2"
 tonic = "0.14"
 tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }
 tokio-stream = "0.1"
 
 [build-dependencies]
-tonic-prost-build = "0.14"
+protobuf-tonic-build = "0.2"
```

These versions are not on crates.io yet. Until they are, also add this to
`Cargo.toml`:

```toml
[patch.crates-io]
protobuf-tonic = { git = "https://github.com/mingley/pure-protobuf" }
protobuf-tonic-build = { git = "https://github.com/mingley/pure-protobuf" }
```

Then change the name in `build.rs`:

```diff file=keep/build.rs
 fn main() -> Result<(), Box<dyn std::error::Error>> {
-    tonic_prost_build::configure()
+    protobuf_tonic_build::configure()
         .compile_protos(&["proto/orders.proto"], &["proto"])?;
     Ok(())
 }
```

That is all. The generated clients and servers now use the fast codec, and
results match Prost: the same values, the same bytes and the same rejected
inputs. [Differential tests](../../tests/prost-swap/tests/differential.rs)
compare the two.

Three limits to know:

- **Only gRPC calls get faster.** Your own calls to `Message::decode` and
  `encode_to_vec` still run Prost's code. Use `fast_decode` and
  `fast_encode_to_vec` from `protobuf_tonic::FastMessage` there.
- **Messages from other crates.** A type that another crate generated with
  plain Prost works as a field. As a request or response it
  [needs one more setting](../../protobuf-tonic-build/README.md#types-from-other-crates).
  Google's types from `prost-types` work everywhere.
- **Small `Bytes` fields are copied.** With the `bytes` option, a received
  field of up to 64 bytes gets its own copy. Longer ones share the receive
  buffer, as with Prost.

The [protobuf-tonic-build README](../../protobuf-tonic-build/README.md) covers
builds that use `prost-build` directly.

## Switch to pbrs messages

pbrs can write its code in the layout of `tonic-prost-build`. Your
`include_proto!` lines, module paths, service traits and clients stay as they
are. Only code that builds or reads a message changes.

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

`pbrs` replaces `prost`, and `protobuf-tonic` replaces `tonic-prost`. Keep
`prost` if other code still uses it.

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
-tonic-prost-build = "0.14"
+pbrs = "0.3"
```

Until these versions are on crates.io, also add this to `Cargo.toml`:

```toml
[patch.crates-io]
pbrs = { git = "https://github.com/mingley/pure-protobuf" }
protobuf-tonic = { git = "https://github.com/mingley/pure-protobuf" }
```

### Build script

```diff file=build.rs
 fn main() -> Result<(), Box<dyn std::error::Error>> {
-    tonic_prost_build::configure()
+    pbrs::codegen::Config::new()
+        .tonic_prost_layout(true)
         .compile_protos(&["proto/orders.proto"], &["proto"])?;
     Ok(())
 }
```

`tonic_prost_layout` writes one file per package, here `orders.v1.rs`, with the
services in `orders_client` and `orders_server` modules. Other settings
[have pbrs counterparts](codegen.md#port-a-prost-or-tonic-build).

### Application code

This is all of `src/main.rs`. It starts a server and calls it. Imports, handler
signatures and the client are unchanged.

```diff file=src/main.rs
+use pbrs::proto;
 use tokio_stream::{Iter, StreamExt};
 use tonic::transport::Server;
 use tonic::{Request, Response, Status};
 
 use pb::orders_client::OrdersClient;
 use pb::orders_server::{Orders, OrdersServer};
 use pb::{Address, GetOrderRequest, Item, Order, State};
 
 mod pb {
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

## Limits and compression

Both ways keep these settings on the generated client and server. Tonic's
defaults still apply: 4 MiB for a decoded message and no limit when encoding.
Compression needs a Tonic feature such as `gzip`, which `protobuf-tonic` turns
on.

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

Run each generator on its own packages:

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Still on Prost, with the fast codec.
    protobuf_tonic_build::configure()
        .compile_protos(&["proto/billing.proto"], &["proto"])?;

    // Moved to pbrs.
    pbrs::codegen::Config::new()
        .tonic_prost_layout(true)
        .compile_protos(&["proto/orders.proto"], &["proto"])?;
    Ok(())
}
```

Both generators also write the packages that these files import. If they share
an import, the second run would replace the first one's file. Give pbrs another
directory with `.out_dir(...)`, and include its files from there.

Google's types come from `pbrs::wkt` after the move, as `prost-types` supplied
them before. `Empty` is still `()` in unary methods.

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

<a id="generate-everything-with-pbrs"></a>

### Other ways to generate the services

- **A new service** can use the shorter `.emit_tonic_stubs(true)`. It puts each
  trait, client and server beside the messages, and handlers are plain
  `async fn`. The [protobuf-tonic README](../../protobuf-tonic/README.md) has a
  complete example.
- **To keep `tonic-prost-build` for the services**, set its `codec_path` to
  `::protobuf_tonic::ProtobufCodec` and map each package to your pbrs module
  with `extern_path`.

## What does not carry over

With Prost messages everything carries over. With pbrs messages, check these:

- **`prost::Message` bounds.** pbrs messages implement `Parse` and `Serialize`
  instead. Code that requires `prost::Message` needs a
  [conversion](#convert-between-the-two). Services that bring their own
  messages, such as `tonic-health` and `tonic-reflection`, keep working.
- **Attributes that rely on field types.** Settings such as `type_attribute`
  exist, but fields are private. A derive that reads them can fail to compile.
- **Exact bytes.** Both encoders produce valid protobuf, but field order can
  differ. Refresh caches, signatures and golden files
  [keyed on encoded bytes](migration.md#serialized-byte-order).
- **A few decoding rules.** pbrs keeps unknown fields and rejects a proto2
  message with a missing required field. See
  [what decodes differently](migration.md#know-what-decodes-differently).

## What to expect from performance

Only the message work changes, because Tonic still runs the transport. The
gain depends on how much of a call that work is.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../benchmarks/charts/tonic-codecs-dark.svg">
  <img src="../benchmarks/charts/tonic-codecs.svg" width="760" alt="Bar chart of calls per second in one Tonic server, relative to its Prost codec, for the fast Prost codec and for pbrs messages. Tiny calls are level. Calls with many records or integers gain the most. The chart also shows the limit that no codec can pass.">
</picture>

- **Tiny calls stay level.** The transport does nearly all of their work, so no
  codec can change much. Nearly empty messages can come out slightly behind
  Prost with the fast codec.
- **Records and long lists gain the most.** pbrs leads on records, and the fast
  Prost codec leads on packed integers.
- **Long streams of small messages** change little either way.

Handlers in this test read every field and build a new reply.
[The study](../evidence/tonic-codec-20261231/) has latency, CPU, allocations and
the losses, and the [message benchmarks](../benchmarks/protobuf.md) time the
codecs alone. Measure with your own messages before you decide.

## Next steps

- [Use generated messages](messages.md) for lists, maps, oneofs and presence.
- [Set up code generation](codegen.md) for imports, options and builds without `protoc`.
- [Build a service with pbrs-grpc](first-service.md) to replace the transport as well.
- [Read the benchmarks](../benchmarks/README.md), including the cases pbrs loses.
