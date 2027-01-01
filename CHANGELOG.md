# Changelog

## Unreleased

The next release is `pbrs` 0.3.0 with `pbrs-grpc` and `protobuf-tonic` 0.2.0.
The adapters expose `pbrs` types, so they need new versions too. The crates
`protobuf-tonic-build` and `protobuf-tonic-derive` are new.

### pbrs

- **Overlong numbers follow Google's decoders.** A ten-byte varint with bits
  above 64 now parses, and those bits are dropped. It was an error before. A
  length padded to more than five bytes is now an error.
- **Merging native messages no longer loses deeply nested data.** `merge_from`
  copies field by field instead of through the wire format, so a source nested
  over 100 levels merges completely. Regenerate bindings to get this; older
  bindings compile and merge as before.
- **Native bindings now match Google's protobuf v4 Rust API.** Google's own
  API test suites compile and pass without edits. Regenerate bindings, then
  update code that relied on these differences:
  - A message getter returns a view such as `ChildView<'_>` instead of
    `&Child`. Call `to_owned()` for a copy, or pass `&msg.child()` where a
    function takes `&Child`, and `msg.child_opt().as_deref()` for
    `Option<&Child>`. `child_mut()` returns `ChildMut<'_>`.
  - Enum setters, repeated enum fields and maps with enum values use the enum
    type instead of `i32`. Convert a number with `into()` for an open enum or
    `try_into()` for a closed one.
  - Repeated bytes and maps with bytes values yield `&[u8]`.
  - A field named `new` has the accessors `new_()` and `set_new()`.
  - Passing an empty array to a repeated setter needs an element type, as in
    `set_ids([0_i32; 0])`.
  - Messages and enums named `Option`, `Result`, `Vec`, `String`, `Box`,
    `Value` or `Type` lose their `Pb` prefix. The bundled
    `google.protobuf.Value` is `pbrs::gencode::Value`, and `PbValue` still
    works as another name for it.
  - In `proto!`, a list now replaces the one from `..base` instead of adding
    to it, and a nested message edits the merged one.
  - Edition 2024 extensions use constants at the root of their package, as in
    `REQUEST_ID.get(&request)`. The `extensions` module and the
    `get_extension` family of methods are gone, and `typed_extension` has no
    effect.
- Every extension has an [`ExtensionId`](docs/guides/reflection.md#typed-extensions)
  constant with `has`, `get`, `set`, `clear` and `get_mut`. It covers all
  field types, repeated extensions, proto2 and Edition 2023 files, and
  messages from other files and crates.
- Edition 2024 messages check the contents of their extensions when parsing
  and include them in JSON and text. Small proto2 and Edition 2023 messages
  now use the bracketed name of an extension there instead of its short name.
- Generated text parsing rejects a second value for a singular field or a
  oneof, like `DynamicMessage` and Google's parsers.
- `proto!` takes message types by path, `unsafe` and `const` blocks, and any
  mix of expressions and messages in lists and maps.
- Each oneof has a `payload()` accessor that returns an enum to match on and
  a `payload_case()` accessor. View getters return data that lives as long as
  the message.
- Repeated and map fields accept closed enums in every edition. Numbers
  without a name go to the unknown fields.
- Setters accept any iterator of convertible values. `ProtoStr` has the
  search and comparison methods of Google's type, and strings and bytes share
  one owned type each.
- Reading packed integers decodes 64 bytes at a time. On one Intel host a
  parse and read of 256 shuffled `uint32` values fell from 3,182 to 557 ns.
  Packed payloads of up to 46 bytes are copied into the field, so they no
  longer keep a shared input buffer alive. See the
  [measurements](docs/evidence/packed-windows-20261231/).
- Reading a fixed-width packed field borrows aligned bytes. On the same host
  a parse and read of 1 MiB of `fixed64` is 6× faster. Lists of byte strings
  parse 2.3 to 2.8× faster and nested messages read up to 1.4× faster. See
  the [comparison with Prost and C upb](docs/evidence/native-records-20261231/).
- Deeply nested messages read 1.5 to 1.7× faster on that host, and a sparse
  record builds 1.3× faster. Regenerate bindings to get this. Values in a
  parsed list share one buffer. A clone of up to 1,024 bytes gets its own copy
  when the buffer is much larger, so it does not hold the whole list. Copy a
  longer value, or one moved out with `mem::take`, to release the rest. See
  the [measurements](docs/evidence/native-nested-20261231/).
- Setting a bytes member of a oneof, or editing a message member through
  its `_mut` accessor, now clears the other members in native bindings.
  Regenerate bindings to get the fix.
- With `reflect` and `rust-out-extensions`, Google Rust bindings can
  [register verified string extensions](docs/upb.md#validate-strings-and-extensions)
  from embedded descriptors, including extensions of types in another crate.
- Dynamic JSON and text parsing checks bracketed extension names against
  the containing message. Replacing a descriptor retires stale registrations.
- The experimental Google kernel skips redundant lookups while scanning
  repeated bytes and strings. Interleaved fields reuse the pending runs
  between short tags. Editing a verified single-field message can reuse
  the field boundaries from parsing.
- A parsed Google message can be edited without decoding all of its fields.
  Up to eight changed fields, including children and collections, are kept
  next to the parsed input and merged into it when serializing. Reading
  one child or collection decodes only that part. A second one, more
  edits or setting a oneof still decode the message, but larger children
  wait until they are used. Its fields share arena chunks instead of many small
  allocations. `FieldSlots` has new variants for raw kernel users.
- Google message types that a thread nearly always changes fully are now
  decoded while their input is checked. [Changing every part](docs/evidence/kernel-onepass-20261231/)
  ran 1.13 to 1.63 times as fast. [Fewer allocations](docs/evidence/kernel-mixed-20261231/)
  then added another 5 to 36%. [Lists](docs/evidence/kernel-lists-20261231/) no longer take a
  lock for each edit. [Short lists and small edits](docs/evidence/kernel-short-20261231/) skip
  most of their allocations. Against the best of four [newer C upb builds](docs/evidence/kernel-peers-20261231/),
  the kernel leads in 250 of 310 cases.
- **The experimental `fixed-kernel` feature** runs Google-generated messages on
  a second kernel, which stores each field at a fixed offset. It passes the same
  API suites and conformance cases as the default kernel, which has not
  changed. See [how to try it](docs/upb.md#try-the-next-kernel) and
  [how fast it is](docs/evidence/kernel-tiny-20270101/README.md).
- **Experimental Google bindings require a build change.** Run
  [`prepare_rust_out`](docs/upb.md#prepare-google-generated-bindings) after
  protoc to tie mutable proxy borrows to their receiver. Native generation
  stays unchanged. The internal arena no longer implements `Clone`, raw
  fusion requires exclusive access, and map handles remain valid during
  ownership transfers.
- Google-generated messages keep short strings and bytes inside their
  field slots. Clones share immutable long values, and replacing a field
  releases its old value. Raw kernel users should initialize
  `MsgData::strs` with `Default::default()` and account for
  `FieldKind::Inline` when matching slots.
- Google bindings can release a previous message tree on replacement
  parses. Decoded maps index larger key sets until an edit or raw borrow.
  The editable copy can retain a second set of keys. For manual kernel
  tables use `MiniTable::new`. Missing trailing slots mean absent fields.
  [Storage and pointer lifetimes](docs/unsafe-invariants.md#2-google-generated-runtime)
- Decode packed integers in groups. A single small value or up to eight
  one-byte booleans can borrow a static slice on first read. Regenerated
  bindings can parse a short nested message during validation and forward
  its original bytes until edited.
- Regenerate bindings to share large fixed-width packed fields with
  `parse_bytes` input. Shared fields can keep a larger allocation alive.
  [Input lifetimes](docs/guides/bytes.md)
- Added bulk operations on repeated values, map membership checks and
  [in-place edits](docs/upb.md#editing-repeated-messages) for repeated messages.
- Reuse canonical packed `uint64`, `sint32` and `sint64` bytes on the first
  write. Overlong values and narrowing conversions still normalize.
- Borrow descriptors during JSON decoding. The experimental Google kernel
  can share immutable runs of repeated bytes and strings across clones.
  Clones remain independently editable. Shared data lives until the last
  owning arena drops. [Benchmarks](docs/benchmarks/README.md)
- Accept complete, redundant tags up to five bytes. Truncated tags, overflow
  and field zero still fail. Merging packed runs now reports custom codec errors.
- Fixed field presence in typed and dynamic merges and preserved size agreement
  for packed dynamic values. [Merge semantics](docs/guides/performance.md)
- `Config::tonic_prost_layout(true)` writes the files, modules and traits that
  `tonic-prost-build` writes. A Tonic service can then switch to pbrs messages
  and change only the code that builds or reads them.
  [Guide](docs/guides/tonic.md#switch-to-pbrs-messages)
- Tonic stubs gained `connect`, `with_origin` and `from_arc`, and client methods
  accept a plain message. They no longer need `http` and `tokio-stream` as direct
  dependencies. `build_transport(false)` leaves `connect` out, and
  `trait_attribute` adds attributes to service traits.
- Small messages build faster. Lists and edited fixed-width runs keep their
  vector in the message, which makes messages with many list fields larger.
  Regenerate bindings to get all of it. See the
  [measurements](docs/evidence/small-builds-20261231/).

### pbrs-grpc

- **`LbPolicy` and `LbPolicyConfig` are now `#[non_exhaustive]`.** Add a
  wildcard arm where you match on them.
- Large messages over TLS are faster. Four concurrent streams of 64 KiB or
  1 MiB messages with both ends ours now run at
  [1.11× to 1.38× Tonic](docs/evidence/tls-streams-20270101/README.md). A
  blocked TLS connection holds about 48 KiB of encrypted output, down from 64,
  and one that is receiving in bulk uses a 128 KiB buffer until the socket is
  empty. On Linux the end of a long transfer can arrive about 2 ms later, as
  over plaintext.
- **Every `Stream` of connections is now an `Incoming`.** Pass a
  `TcpListenerStream` to `serve_with_incoming` as it is, and handlers see the
  peer address, Unix credentials and client certificate. The server skips
  I/O errors that concern one connection, such as a reset or a failed TLS
  handshake, and waits out a shortage of file descriptors. A type that is a
  `Stream` of IO results and also implements `Incoming` itself no longer
  compiles; remove one of the two.
- `Channel::connect`, `Endpoint` and generated clients take `http://`,
  `https://` and `unix://` URIs as well as `host:port`. An `https://` target
  trusts the public web roots unless you pass a `ClientTls`.
- One service on a `Router` can have its own interceptors, message limits,
  timeout, RPC cap and compression: mount
  `Server::new(GreeterServer::new(g)).max_decoding_message_size(n)`, or the
  result of `GreeterServer::new(g).intercept(f)`, which did not compile there.
- **Settings of a generated server now apply on a `Router`.** They were
  dropped without notice. `GreeterServer::new(g).max_decoding_message_size(n)`
  limits that service only, and so do its timeout, RPC cap, send buffer and
  compression. Serving fails with `FAILED_PRECONDITION` if the service has a
  different value for a connection setting such as keepalive; set that on the
  router. Regenerate services to get this.
  [Guide](docs/guides/production-service.md#choose-what-to-expose)
- `ServiceExt::layer` puts one service inside a Tower layer, and
  `Router::layer` all of them (`tower` feature).
  [Guide](docs/grpc.md#tower-and-custom-codecs)
- Handlers behind `Router::into_tower_service` see the request extensions, peer
  address and client certificate of the outer HTTP server.
- Balanced channels accept `https://` endpoints with their own `ClientTls`, and
  `unix://` endpoints. An endpoint with other connection settings or a user
  agent of its own is rejected; they had no effect before.
  [Guide](docs/guides/transport-controls.md#balance-across-a-list-of-endpoints)
- `Endpoint::tls_config` now also applies over the stream of a custom
  connector, where it had no effect. Remove it if the connector already does
  TLS.
- `Endpoint` has setters for frame, header table, reset and send buffer limits
  and compression, and `config` to read its settings.
- `Endpoint` has builder methods for timeouts, TLS, user agent, windows,
  keepalive and TCP options. `connect_with_redial` and
  `connect_with_connector_lazy` call your connector again after a disconnect.
- `Endpoint::balance_keyed` returns a channel whose endpoints you insert and
  remove by key. It can start empty, and so can `Endpoint::balance_channel`.
- `trace_fn` on `Router`, `Server` or one service runs each call in a
  `tracing` span of your choice.
- `StreamSender::send_all` uploads a whole stream, and
  `Streaming::from_messages` makes one from an iterator. `HealthReporter` can
  name a service by its generated type with `set_service_serving`. Messages
  convert into `Request` and `Response` with `into()`.
- `Status` gained `with_metadata`, `from_header_map`, `add_header` and
  `into_http` for use in Tower layers and HTTP handlers.
- `Server` and `Router` gained setters for the response codec, adaptive
  windows and gRPC-Web origins. Before, these needed a `ServerConfig`.
- TCP connections from an `Incoming` get the server's TCP options, including
  `TCP_NODELAY`.
- `ServerTls::builder` and `ClientTls::builder` read certificates, keys and
  trusted CAs from files, and pick up new ones without a restart. If a file is
  damaged, the last good version stays in use. [Guide](docs/guides/tls.md)
- `SpiffeBundleMap` trusts peers by the trust domain of their SPIFFE ID.
  xDS certificate providers read one from `spiffe_trust_bundle_map_file`. A
  bootstrap document with that field was an error before.
- `CrlProvider` supplies certificate revocation lists. `DirectoryCrlProvider`
  follows a directory, and `StaticCrlProvider` takes lists you already have.
  An issuer can have several lists with different scopes.
- `observe_handshakes` on `ServerTls` and `ClientTls` also reports failed TLS
  handshakes, and why they failed. `otel::Metrics` can count them as
  `grpc.client.tls.handshakes` and `grpc.server.tls.handshakes`.
- `ClientTls::key_log_file` and `with_handshake_observer` on
  `XdsServerConfig::fallback_tls` now also apply where xDS supplies the TLS
  settings.
- **Servers now close connections from clients that send PINGs too often.**
  The default permits one every five minutes during a call and one every two
  hours without, like other gRPC servers. If clients use a shorter keepalive
  interval, set `ServerConfig::permit_keep_alive_time` and
  `permit_keep_alive_without_calls` before upgrading. PINGs that measure
  bandwidth when a message arrives, as grpc-go sends, stay permitted.
  [Guide](docs/guides/transport-controls.md#limit-the-pings-that-clients-send)
- Six causes of closed connections and stuck calls with grpc-go, gRPC C core
  and grpc-js peers are fixed. The
  [peer stress test](tests/interop/README.md#stress-against-other-implementations)
  found them:
  - A client that cancels many calls at once no longer loses its connection to
    `too_many_resets`. `DEFAULT_MAX_PENDING_ACCEPT_RESET_STREAMS` is now 256
    instead of 20, and the default follows a higher stream limit up to 1,024.
  - Messages that arrive for calls the client already cancelled no longer
    close the connection with `too_many_internal_resets`.
  - With connection ages or a graceful shutdown, a server no longer fails the
    calls it accepted when a C core client starts another one too late.
  - A call that starts just before a server's GOAWAY arrives now reaches that
    server. Uploads and two-way calls could fail with `UNAVAILABLE`.
  - With `adaptive_window`, responses that nobody reads no longer stop other
    calls on the connection. The connection now has the window of
    `adaptive_window_max_size` from the start, and each stream grows to half
    of it.
  - With `adaptive_window`, a client that reads slowly no longer sends PINGs
    that grpc-go and C core servers refuse.
- Connecting over TLS to a server that leaves Nagle's algorithm on no longer
  waits 40 ms for a delayed acknowledgment on Linux.
- **Client keepalive PINGs now stop while no call is active.** Set
  `ChannelConfig::keep_alive_while_idle(true)` for the old behavior.
- A channel can open more connections to a backend while calls wait for its
  stream limit, with `ChannelConfig::max_connections_per_subchannel`, the
  service config or xDS. It works with every load balancing policy and closes
  the added connections when idle.
  [Guide](docs/guides/transport-controls.md#open-more-connections-at-the-stream-limit)
- `otel::channel::observe` records connections, weighted round robin and
  outlier detection for the whole process, including first connections and why
  each one ended. `otel::Metrics` can label attempts with the xDS cluster and
  locality, and calls with a `TelemetryLabel` from the request.
  [Guide](docs/guides/operations.md#use-opentelemetry)
- `otel::Metrics` on a server reports `other` for calls that reached no
  method.
- Servers can take TLS settings, routes and RBAC access rules from an xDS
  control plane with `Router::serve_xds` and the `xds` feature.
  [Guide](docs/guides/xds.md#servers)
- `xds:` channels keep the calls of a session on one backend with the
  `stateful_session` filter. The guide shows
  [how to pass the cookie on](docs/guides/xds.md#keep-a-session-on-one-backend).
- `ring_hash` places an endpoint by its `hash_key` from the control plane or
  `ResolvedEndpoint`, so it keeps its share when its address changes. Calls
  without the configured `requestHashHeader` no longer open a connection each:
  they share connections and open one at a time.
- `xds:` channels read the `trusted_xds_server` and `fail_on_data_errors`
  [server features](docs/guides/xds.md#trust-the-control-plane-with-more).
- Clients that tonic generates work on `xds:` channels with the `tonic` and
  `xds` features. Routes, timeouts, retries, faults, circuit breakers and
  load reports apply to them.
- Backend metrics in trailers now reach weighted round robin and custom
  policies for tonic clients.
- An endpoint can have several addresses, such as IPv6 and IPv4. Use
  `ResolvedEndpoint::with_alternate` in a resolver, or
  `additional_addresses` in xDS endpoints. A new connection tries them in
  order, and load balancers count the endpoint once.
- `otel::xds::observe` records metrics about xDS clients and their control
  planes, with the `otel` and `xds` features.
- `Router::add_admin_services` mounts channelz and, with the `xds` feature,
  the client status service (CSDS). It shows the xDS resources of the process
  and why an update was rejected.
- Applications can supply their own load balancing policies. Implement
  `lb::LoadBalancer`, return it from `LbPolicyFactory::build` and name it in
  `loadBalancingConfig`. A policy sees each call's path and metadata and
  learns how each attempt ended.
  [Example](docs/service-config.md#write-your-own-load-balancing-policy)
- Applications can supply their own resolvers for one channel with
  `ResolverConfig::with_resolver` or for all with
  `register_resolver_factory`. `BuiltResolver::spawn` runs the update loop.
  [Example](docs/resolver-contract.md#write-your-own-resolver)
- A failed connection now brings the next DNS lookup forward, no sooner than
  `min_refresh` after the last one.
- A method `timeout` in the service config now also limits requests that set a
  longer timeout of their own, as in other gRPC implementations. The request's
  timeout used to win.
- Calls that a caller stopped polling, as `select!` can, no longer block later
  calls on the same channel. Two such calls could hold both connection
  attempts, and in a channel with a resolver or load balancer one call could
  keep a lock that every other call needs. xDS certificate loading and
  `BearerCredentials` had the same problem. Choosing a connection from several
  threads at once is also faster.
- `xds:` channels report load to the control plane (LRS) for clusters that ask
  for it, including the ORCA metrics the cluster selects.
- xDS circuit breakers count requests from every channel in the process.
- `otel::trace::ClientSpans` records a client span for each call, with a child
  span for each attempt.
  `ServerTracing` spans now end with the call instead of the handler, and
  carry the status code of failed calls. `Outgoing::on_end` and `Rpc::on_end`
  let other interceptors run code with the final status.
- Client observers, channelz and OpenTelemetry now end a server-streaming or
  bidirectional call when its response stream ends. They reported `OK` as
  soon as headers arrived, so later failures and early drops were invisible.
  Call durations for these calls now cover the whole stream.
- `otel::Metrics` records message sizes for each attempt and server call,
  and retries, hedges and backoff for each client call. Histograms suggest
  the gRPC bucket boundaries instead of the SDK defaults. Custom observers
  can use `on_attempt_message_bytes`, `on_server_message_bytes` and
  `on_call_retries`.
- The optional `xds` feature routes calls with an xDS control plane. Connect
  to `xds:///service` and supply a bootstrap document. Routes, weighted
  clusters, locality failover, retries, timeouts, circuit breaking, outlier
  detection and fault injection apply to all four native call types. Clusters
  can require TLS and mutual TLS. See the
  [guide](docs/guides/xds.md) for limits.
- `Channel::call_credentials` adds per-call credentials to every call shape.
  `BearerCredentials` caches a token, shares one fetch between calls and renews
  it early. It can read JWT files. Tokens are never sent without TLS.
- The server writes output from concurrently ready streams together. On one
  saturated core this raised throughput for eight ping-pongs per call by
  [about 46%](docs/evidence/server-gather-20261231/README.md). Connections
  with eight or fewer open streams write at once, which speeds up ping-pongs
  by 2 to 4% when cores are idle.
- A client-streaming handler stays on its connection's task until it has
  used 100 µs, then moves to its own task. With idle cores and a Tonic
  client, eight-message uploads went from 0.98× to
  [1.11× Tonic](docs/evidence/upload-placement-20261231/README.md) and
  server CPU per call fell by half.
- Large messages that wait for the same connection now share a socket write, up
  to 512 KiB. A peer with the default 16 KiB frame limit also gets a large
  message in one write. Streams of 64 KiB messages to a Tonic client or server
  used to trail Tonic and now lead it.
  [Measurements](docs/evidence/mixed-ends-20270101/README.md)
- Streams of 16 and 64 KiB messages over plaintext are faster. On 64 KiB
  messages the client went from 0.81× to
  [1.13× Tonic](docs/evidence/bulk-data-20261231/README.md) receiving
  replies, and the server from 0.81× to 1.14× receiving uploads. On Linux
  the end of a long transfer can arrive about 2 ms later.
- Four concurrent streams of 1 MiB messages over plaintext now lead Tonic with
  both ends ours, at
  [1.14× for replies and 1.06× for uploads](docs/evidence/large-messages-20270101/README.md).
  They were at 0.84× and 0.88×. `DEFAULT_MAX_FRAME_SIZE` grew from 1 MiB to
  1,088 KiB so that such a message fits one DATA frame. A message of up to
  three times `max_send_buffer_size`, and at most 1,088 KiB, is now queued
  whole. An active connection may keep up to 4 MiB of released buffers in each
  direction. One call at a time and 3 MiB messages still trail Tonic.
- A bidirectional stream that is alone on its connection runs on the
  connection's own tasks, and the connection lock retries before it sleeps.
  With idle cores, calls of eight ping-pongs reach
  [1.65× Tonic](docs/evidence/lone-pingpong-20261231/README.md) one at a time
  and 1.16× eight at a time. Do not block in such a stream or handler,
  even with `block_in_place`: it stops the connection.
- Resolvers can attach weights and nested groups to endpoints with
  `Resolution::from_endpoints`. `ring_hash` and shuffled `pick_first` use
  the weights, `priority` reads its members from the groups, and
  `outlier_detection` splits traffic between groups by weight.
  Changing groups or weights keeps existing connections.
- At the peer's stream limit, client calls open streams in arrival order.
  Later calls no longer take a freed slot first, which cuts tail latency
  and raises the median. A call that is not polled gives up its turn
  within 20 ms. If the connection drops, calls that had sent nothing are
  retried on a new one.
- A call is no longer retried automatically when the client closes the
  connection over a protocol error. The server may already have run it.
  Only a GOAWAY from the server shows that a call was not processed.
- TCP and Unix servers keep listening when `accept` fails for one
  connection or for lack of file descriptors. They used to stop serving
  and return the error. A type that implements `Incoming` itself still decides.
- The default small-DATA budget now follows the connection window and
  stream limit instead of a fixed 25,600 units. Default servers no longer
  close connections from clients with about 105 or more small unread
  requests in flight. An explicit `data_frame_budget` keeps its meaning.
  [Budget details](docs/resource-budgets.md)
- A long backlog of small unread DATA no longer keeps whole read buffers
  alive. Shrinking a send reservation wakes the connection when that
  credit lets another stream send.
- Client request admission releases both HTTP/2 locks before waking
  the connection. Server observers and binary logs now record a peer
  reset while waiting for a reply or for DATA credit.
- Uploads check cancellation and deadlines between encoding callbacks.
  Cancelling a queued HTTP/2 stream sends its opening headers and reset
  without waiting for DATA credit or sending its queued body.
- Flow-controlled writes reuse the observed grant when sizing a prefix.
- Release oversized idle HTTP/2 buffers and bound staging reservations.
  A split gRPC header can share a contiguous compressed payload.
- Default fixed HTTP/2 receive credit is now 8 MiB per stream and
  16 MiB per connection. One unread stream leaves room for another.
  Use `DEFAULT_STREAM_WINDOW_SIZE` for the new default or set
  `initial_stream_window_size(DEFAULT_WINDOW_SIZE)` to keep 16 MiB per
  stream. Adaptive mode keeps its own settings.
- Limit concurrent connection attempts per pool slot. Keep health,
  load reports and retirement timers tied to the selected connection.
  [Channel behavior](docs/decisions/channel-architecture.md)
- Batch ready server responses and send final trailers alongside DATA
  when possible. Client and server share HTTP/2 settings and clamp
  configured window and frame sizes to the supported range.
- Preserve the HPACK never-indexed flag when an earlier call used the
  same header value without marking it sensitive. Sensitive literals
  bypass the encoder cache.
- Keep the request target, metadata and compression settings with each
  HTTP/2 stream across worker changes. Standard requests and responses
  can reach the encoder without building a complete HTTP header map.
- On a multithreaded Tokio server with the default executor, poll new
  calls once on the connection and hand suspended calls to workers.
  [Execution and shutdown](docs/decisions/grpc-execution.md)
- Share response handling across all four call shapes. Use the number of
  ready messages to reserve space for the first streaming batch.
- Honor the original deadline across synchronous logging and interceptors.
  Preserve cancellation, peer status and trailers during response decoding.
- Added bounded [upload replay](docs/service-config.md#retrying-a-small-client-upload).
  Only enable retries for operations safe to repeat. Updated shared retry
  accounting and binary logging across attempts.
- Apply DNS balancing changes on live channels and support
  [startup recovery](docs/resolver-contract.md#recovering-from-an-invalid-first-dns-config).
- Preserve custom response metadata, back off keepalive PINGs on peer
  rejection and handle HPACK insertion counter wrap without panicking.

### protobuf-tonic

- **Tonic services can keep their Prost messages and still get a faster codec.**
  Replace `tonic-prost-build` with the new `protobuf-tonic-build` and
  `tonic-prost` with `protobuf-tonic`. Structs, builder options and application
  code stay the same.
  [Guide](docs/guides/tonic.md#keep-your-prost-messages) ·
  [Measurements](docs/evidence/tonic-codec-20261231/)
- `FastMessage` and `FastProstCodec` are the trait and the codec behind it. Use
  `fast_decode` and `fast_encode_to_vec` outside gRPC calls.
- Received pbrs messages below 4 KiB are parsed in place. They no longer keep
  Tonic's whole receive buffer alive.
- Encoding Google kernel and dynamic messages no longer walks them twice.

[Earlier unreleased changes in detail](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/CHANGELOG.md#unreleased)

<a id="release-0-2-4"></a>
## 0.2.4 / 0.1.3 (2026-12-10)

Both adapters require pbrs 0.2.4 for runtime and build-time generation.
This release includes fixes to generated bindings, RPC retry budgets
and binary logging.

[Release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.4) ·
[Checksums](docs/release-readiness.md#published-versions) ·
[Full notes](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/CHANGELOG.md#release-0-2-4)

<a id="release-0-2-3"></a>
## Previous releases

[0.2.3 / 0.1.2](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/CHANGELOG.md#release-0-2-3) ·
[All release notes](https://github.com/mingley/pure-protobuf/releases) ·
[Historical changelog](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/CHANGELOG.md)
