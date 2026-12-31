# Architecture

The [mingley/pure-protobuf](https://github.com/mingley/pure-protobuf) workspace
keeps message encoding independent of HTTP/2. Applications can depend on
`pbrs` alone or pair it with either gRPC crate.

| Crate | Boundary | Start here |
| --- | --- | --- |
| `pbrs` | Generate and read protobuf messages | [Message traits](../src/message.rs) · [Generator](../src/codegen.rs) |
| `pbrs-grpc` | Serve or call gRPC methods with native or optional Prost messages | [CodecMessage](../pbrs-grpc/src/codec.rs) · [Service](../pbrs-grpc/src/server/dispatch.rs) · [Channel](../pbrs-grpc/src/client/channel.rs) |
| `protobuf-tonic` | Use pbrs messages with Tonic's transport and Tower middleware | [ProtobufCodec](../protobuf-tonic/src/lib.rs) · [Tonic stubs](../src/codegen/tonic_stubs.rs) |

## Follow a message

1. At build time, [code generation](../src/codegen/descriptors.rs) loads a
   descriptor set from `protoc` or disk. The [parser](../src/codegen/parse.rs)
   and [encoder](../src/codegen/encode.rs) emit field-specific Rust. Change
   the generator for schema-specific decisions and [wire primitives](../src/wire.rs)
   for behavior shared across schemas. Generated code reaches those helpers
   through [`pbrs::rt`](../src/rt.rs).
2. At runtime, `Parse::parse` takes a slice. `Parse::parse_bytes` takes ownership
   of a `Bytes` buffer, so [lazy fields](../src/lazy.rs) and [packed scalars](../src/packed.rs)
   can retain validated ranges. A small range can keep its backing allocation
   alive. Test the lifetime after dropping the input and after editing a field.
3. `Serialize::encode` appends to a caller's buffer. `serialize` returns an
   owned vector. After mutation, check that `serialized_len()` agrees with
   both paths and that decoding preserves unknown fields.

Two other paths have their own storage. [Reflection](../src/dynamic.rs)
uses a `DescriptorPool` to read and edit a `DynamicMessage`. Google's
`protoc --rust_out` bindings use the experimental [compatibility kernel](../src/runtime.rs).
The [decoder](../src/runtime/decode.rs) uses the linked schema for scalar
dispatch. [Packed values](../src/runtime/decode/packed.rs),
[repeated strings](../src/runtime/decode/strings.rs) and
[required fields](../src/runtime/decode/required.rs) have separate checks.
A parsed message that is only edited in places [stays deferred](../src/runtime/layout/deferred.rs).
It keeps its verified input and merges the edits when encoding. Reading
one child or list decodes only that part. Message types that a thread nearly
always changes fully are [decoded during the check](../src/runtime/usage.rs) instead.
The [arena](../src/runtime/arena.rs) owns the data behind generated pointers.
Following Bonwick's object caching principle (*The Slab Allocator*, USENIX
1994), a thread can reuse one empty root allocation. The
[ownership checks](unsafe-invariants.md#23-arena-allocation-and-ownership-transfer)
explain when reuse is safe.

### When a packed integer becomes a Rust value

A protobuf varint ends at a byte whose high bit is clear. A
[continuation mask](../src/wire.rs) records those bits across a block.
Counting the clear bits in a validated run gives the number of slots to
reserve. Consecutive values of equal width can share the same shifts.
A value spanning blocks, including a ten-byte signed integer, still has
to meet the [scalar wire rules](unsafe-invariants.md#11-simd-varints).

[Masked VByte](https://arxiv.org/abs/1503.07387) also finds boundaries from
continuation bits. [Stream VByte](https://arxiv.org/abs/1709.08990) separates
the control bytes from the data. We derive temporary controls in registers
so the original protobuf bytes stay available for forwarding. Compare
[upb's packed loop](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/decode_fast/field_varint.c)
using both repeated inputs and a changing sequence of integer widths.

[Storage tests](../tests/repeated_storage.rs) count bytes through the first
read and two appends. Exact reservation can move a large allocation to the
first edit. Above the minimum four slots the initial estimate allows up to
one extra slot per eight values, rounded up, capped at the next power of two.

## Follow a native RPC

[How an RPC runs](decisions/grpc-execution.md) covers task scheduling,
admission, deadlines and the lifetime of queued data.

- **Client.** A [generated stub](../src/codegen/native_stubs.rs) calls a
  `Channel`. Its [pool](decisions/channel-architecture.md) routes attempts and manages connections.
  An [attempt](../pbrs-grpc/src/client/call.rs) tracks whether the request
  may have run on the peer. An ambiguous disconnect after sending data
  cannot justify a [transparent retry](retry-contract.md).
- **Transport.** Both endpoints use Tokio. The [transport module](../pbrs-grpc/src/transport/mod.rs)
  handles streams and flow control through an [embedded HTTP/2 backend](../pbrs-grpc/src/h2_backend/README.md).
  Plaintext uses prior-knowledge HTTP/2. TLS requires ALPN `h2`. With mTLS,
  `Rpc::peer_identity` exposes the verified client certificate chain.
  The service decides which methods that identity can call.
- **Server.** The [connection loop](../pbrs-grpc/src/server/connection.rs)
  checks headers and admission limits before dispatch. The generated server
  consumes an [`Rpc`](../pbrs-grpc/src/server/rpc.rs) with the declared call
  shape. Unary and streaming requests prepare a result. `Prepared::write`
  applies the response interceptor, checks the deadline and records completion.
  [`ResponseWriter`](../pbrs-grpc/src/server/drain.rs) sends one message or
  drains a stream. A handler observes cancellation through `Request::cancelled()`.
- **Framing.** HTTP/2 DATA boundaries can split or combine gRPC messages.
  The [reader](../pbrs-grpc/src/wire/frame_reader.rs) checks the five-byte
  prefix before reserving space for a payload. The [stream writer](../pbrs-grpc/src/wire/out_batch.rs)
  batches messages. Preserve backpressure and terminal status on partial
  writes, cancellation and [limit failures](resource-budgets.md).

## Test a change

Start with the [test commands](documentation-map.md). For a regression, add a
case at the boundary where a caller can observe the failure.

| Change | Example tests |
| --- | --- |
| Generated messages | [Parsing and mutation](../tests/runtime.rs) · [Repeated field allocations](../tests/repeated_storage.rs) |
| Reflection | [Binary fixtures](../tests/differential_binary.rs) · [Parser agreement](../tests/table_parse.rs) |
| Google compatibility | [Arena ownership, wire format and layout](../tests/upb_kernel.rs) |
| Native gRPC | [Hostile peers](../pbrs-grpc/tests/hostile.rs) · [Resource limits](../pbrs-grpc/tests/resource_bounds.rs) · [Retry safety](../pbrs-grpc/tests/retry_safety.rs) |
| Tonic adapter | [Interoperability](../protobuf-tonic/tests/interop.rs) · [Buffer ownership](../protobuf-tonic/tests/codec_buffers.rs) |

For a [benchmark](benchmarks/running.md), compare identical inputs before and
after the change. Measure parsing alone and reading every field separately.
For transport work, keep the codec and one endpoint fixed. Check throughput,
tail latency and errors at the same load. Measure allocations and retained
memory separately from timing. See the [current results](benchmarks/README.md).
