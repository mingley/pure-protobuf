# Architecture

This page shows how the code fits together, so you can find the right file
before you change something. The [mingley/pure-protobuf](https://github.com/mingley/pure-protobuf)
workspace has three main crates. Messages know nothing about HTTP/2, so you can use
`pbrs` alone or with either gRPC crate.

| Crate | What it does | Start reading |
| --- | --- | --- |
| `pbrs` | Generates, reads and writes protobuf messages | [Message traits](../src/message.rs) · [Generator](../src/codegen.rs) |
| `pbrs-grpc` | Serves and calls gRPC methods | [Codec](../pbrs-grpc/src/codec.rs) · [Service](../pbrs-grpc/src/server/dispatch.rs) · [Channel](../pbrs-grpc/src/client/channel.rs) |
| `protobuf-tonic` | Carries pbrs and Prost messages over Tonic | [ProtobufCodec](../protobuf-tonic/src/lib.rs) · [Fast Prost codec](../protobuf-tonic/src/fast/mod.rs) · [Tonic stubs](../src/codegen/tonic_stubs.rs) |

`protobuf-tonic-build` wraps `tonic-prost-build` for services that keep their
Prost messages. It adds [FastMessage](../protobuf-tonic-derive/src/lib.rs), a
derive macro that writes the faster encoder and decoder from Prost's own field
attributes.

**On this page:** [The crates](#the-crates) · [Follow a message](#follow-a-message) ·
[Follow a native RPC](#follow-a-native-rpc) · [Test a change](#test-a-change)

## The crates

```mermaid
flowchart TD
    schema[".proto schema"] --> gen["Generator in pbrs<br/>(build time)"]
    gen --> messages["Generated messages"]
    gen --> nstubs["Native stubs"]
    gen --> tstubs["Tonic stubs"]
    messages --> pbrs["pbrs runtime"]
    nstubs --> grpc["pbrs-grpc<br/>server and client"]
    tstubs --> adapter["protobuf-tonic<br/>codec"]
    grpc --> pbrs
    adapter --> pbrs
    grpc --> h2["Embedded HTTP/2 backend"]
    adapter --> tonic["Tonic"]
```

`pbrs-grpc` does not depend on Tonic by default. Optional features add Prost
messages, Tower and Tonic interoperability, gRPC-Web, OpenTelemetry and xDS.

## Follow a message

**1. Generate.** At build time, [code generation](../src/codegen/descriptors.rs)
loads a descriptor set from `protoc` or from disk. The [parser](../src/codegen/parse.rs)
and [encoder](../src/codegen/encode.rs) emit Rust for each field. Change the
generator for a decision that depends on the schema. Change the
[wire functions](../src/wire.rs) for behavior that all schemas share. Generated
code reaches them through [`pbrs::rt`](../src/rt.rs).

**2. Parse.** `Parse::parse` takes a slice. `Parse::parse_bytes` takes a `Bytes`
buffer, so [strings, bytes and nested messages](../src/lazy.rs) and
[packed numbers](../src/packed.rs) can keep checked ranges of it instead of
copying. A small range can keep the whole buffer alive. When you change this,
test the field after dropping the input and after editing it.

**3. Write.** `Serialize::encode` appends to a buffer you supply. `serialize`
returns a new vector. After an edit, check that `serialized_len()` agrees with
both and that unknown fields survive a round trip.

[Runtime design](design.md) explains the storage of each field type.

### Other ways to hold a message

[Reflection](../src/dynamic.rs) uses a `DescriptorPool` to read and edit a
`DynamicMessage` when the type is only known at run time.

Google's own `protoc --rust_out` bindings use an experimental
[compatibility kernel](../src/runtime.rs) with separate storage:

- The [decoder](../src/runtime/decode.rs) follows the schema tables linked by
  Google's code. [Packed values](../src/runtime/decode/packed.rs),
  [repeated strings](../src/runtime/decode/strings.rs) and
  [required fields](../src/runtime/decode/required.rs) have their own checks.
- A parsed message [keeps its checked input](../src/runtime/layout/deferred.rs)
  when a program edits only parts of it. Encoding merges the edits. Reading one
  child or list decodes only that part.
- A thread that nearly always changes all of a message type
  [decodes it during the check](../src/runtime/usage.rs) instead.
- An [arena](../src/runtime/arena.rs) owns the data behind generated pointers. A
  thread can reuse one empty root allocation, following Bonwick's object caching
  (*The Slab Allocator*, USENIX 1994). The
  [ownership rules](unsafe-invariants.md#23-arena-allocation-and-ownership-transfer)
  say when that is safe.

### When a packed integer becomes a Rust value

A protobuf varint ends at a byte whose high bit is clear. The decoder reads a
block of bytes and records those bits in a [continuation mask](../src/wire.rs).
Counting the clear bits gives the number of values, so it can reserve space
once. Neighboring values of equal width share the same shifts. A value that
crosses two blocks still has to meet the
[scalar wire rules](unsafe-invariants.md#11-simd-varints).

[Masked VByte](https://arxiv.org/abs/1503.07387) finds boundaries the same way.
[Stream VByte](https://arxiv.org/abs/1709.08990) stores its control bytes apart
from the data. Here the controls are temporary, so the original protobuf bytes
stay available for forwarding. For comparison, see
[upb's packed loop](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/decode_fast/field_varint.c).
Measure with both repeated inputs and a changing sequence of widths.

[Storage tests](../tests/repeated_storage.rs) count the bytes allocated by the
first read and by two appends. Reserving exactly can move a large allocation to
the first edit. Above the minimum of four slots, the first estimate allows up to
one spare slot per eight values, capped at the next power of two.

## Follow a native RPC

```mermaid
sequenceDiagram
    participant App as Your client code
    participant Channel
    participant H2 as HTTP/2 connection
    participant Server as Server connection
    participant Handler as Your handler
    App->>Channel: call a generated stub
    Channel->>H2: pick a connection, open a stream
    H2->>Server: HEADERS and DATA
    Server->>Server: check headers, limits and deadline
    Server->>Handler: decoded request
    Handler-->>Server: one reply or a stream
    Server-->>H2: DATA, then the final status
    H2-->>App: decoded reply and status
```

[How an RPC runs](decisions/grpc-execution.md) covers tasks, deadlines and who
owns queued data.

**Client.** A [generated stub](../src/codegen/native_stubs.rs) calls a
`Channel`. Its [pool](decisions/channel-architecture.md) picks a connection. An
[attempt](../pbrs-grpc/src/client/call.rs) tracks whether the peer may have run
the request. If a connection drops after data was sent, the outcome is unknown,
so the client cannot [retry on its own](retry-contract.md).

**Transport.** Both endpoints use Tokio. The [transport module](../pbrs-grpc/src/transport/mod.rs)
handles streams and flow control through an [embedded HTTP/2 backend](../pbrs-grpc/src/h2_backend/README.md).
Plaintext uses prior-knowledge HTTP/2. TLS requires ALPN `h2`. With mTLS,
`Rpc::peer_identity` returns the verified client certificate chain, and the
service decides which methods that identity can call.

**Server.** The [connection loop](../pbrs-grpc/src/server/connection.rs) checks
headers and limits before it calls your code. The generated server consumes an
[`Rpc`](../pbrs-grpc/src/server/rpc.rs) with the declared call shape and
prepares a result. `Prepared::write` applies the response interceptor, checks
the deadline and records completion. [`ResponseWriter`](../pbrs-grpc/src/server/drain.rs)
sends one message or drains a stream. A handler can watch for cancellation with
`Request::cancelled()`.

**Framing.** One HTTP/2 DATA frame can hold several gRPC messages or part of
one. The [reader](../pbrs-grpc/src/wire/frame_reader.rs) checks the five-byte
prefix before it reserves space. The [stream writer](../pbrs-grpc/src/wire/out_batch.rs)
batches messages. A change here must keep backpressure and the final status
intact on partial writes, cancellation and [limit failures](resource-budgets.md).

## Test a change

Start with the [test commands](documentation-map.md). For a bug fix, add a test
where a caller would notice the failure.

| Change | Example tests |
| --- | --- |
| Generated messages | [Parsing and mutation](../tests/runtime.rs) · [Repeated field allocations](../tests/repeated_storage.rs) |
| Reflection | [Binary fixtures](../tests/differential_binary.rs) · [Parser agreement](../tests/table_parse.rs) |
| Google compatibility | [Arena ownership, wire format and layout](../tests/upb_kernel.rs) |
| Native gRPC | [Hostile peers](../pbrs-grpc/tests/hostile.rs) · [Resource limits](../pbrs-grpc/tests/resource_bounds.rs) · [Retry safety](../pbrs-grpc/tests/retry_safety.rs) |
| Tonic adapter | [Interoperability](../protobuf-tonic/tests/interop.rs) · [Buffer ownership](../protobuf-tonic/tests/codec_buffers.rs) · [Same behavior as Prost](../tests/prost-swap/tests/differential.rs) |

For a [benchmark](benchmarks/running.md), use identical inputs before and after
the change. Measure parsing alone apart from reading every field. For transport
work, keep the codec and one endpoint fixed, and compare throughput, tail
latency and errors at the same load. Count allocations and retained memory in a
separate run from timing.

## Next steps

- [Runtime design](design.md): how fields are stored and written
- [Architecture decisions](decisions/README.md): why the code is built this way
- [Check a change](documentation-map.md): which tests to run
- [Open work](../TODO.md): what to improve next
