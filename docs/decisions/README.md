# Architecture decisions

These records explain why a design was chosen, rejected or left as a proposal.
Read the one for your area before you propose a different design.

A record describes a decision, not what ships. For what works today, see
[implementation status](../status.md).

## Messages

| Topic | Decision |
| --- | --- |
| [Runtime and build features](runtime-build-split.md) | Keep one `pbrs` crate. Turn off default features for a smaller runtime. |
| [Table-driven parsing](table-driven-parse.md) | Keep small messages inline. Tables for wider messages are planned, not built. |
| [Arenas for owned messages](owned-arena.md) | Rejected for the current owned API. |
| [Borrowed messages](borrowed-views.md) | Proposed as separate view types. Not approved or built. |
| [Default map entries on the wire](map-entry-wire-parity.md) | Open. pbrs and Prost can write different byte counts for the same map. |
| [Storage for Google-generated messages](upb-kernel.md) | Experimental Rust storage behind Google's generated API. |
| [Compiling `.proto` files without protoc](rust-frontend-route.md) | Proposed: extend `protox` upstream. Until then, use checked descriptor sets. |

## gRPC

| Topic | Decision |
| --- | --- |
| [How an RPC runs](grpc-execution.md) | Who owns each deadline, permit and queued frame. |
| [Why an h2-based engine](h2-engine.md), [how it works now](pbrs-h2.md) | Keep the embedded HTTP/2 backend behind the transport adapter. |
| [Server dispatch](server-dispatch.md) | Poll a call once on its connection. Hand it to a worker if it waits. |
| [Client routing](channel-architecture.md) | Direct channels stay the default. Resolvers are opt-in. |
| [Caller-owned rustls](caller-rustls-config.md) | Accept the application's own TLS configuration. |
| [Compression](compression.md) | Use `miniz_oxide` for gzip and deflate. Zstd is an optional feature that needs Rust 1.87. |
| [xDS](xds-build-vs-reuse.md) | Build it in this repository. It ships as the optional `xds` feature. |

## Tonic and browsers

| Topic | Decision |
| --- | --- |
| [Tonic adoption paths](better-tonic.md) | Keep the crate names. Add optional adapters. |
| [gRPC-Web and Connect](grpc-web-connect.md) | Native gRPC-Web runs over HTTP/2. Connect is separate work. |
| [gRPC-Web over HTTP/1.1](http1-grpc-web.md) | Use a documented Tower recipe, not a native listener. |

## Updating a record

Keep dated measurements and rejected options. When later work changes the
conclusion, add a status note with the date. Do not present an old experiment as
current evidence.

## Next steps

- [Architecture](../architecture.md): how the code fits together
- [Evidence index](../evidence/README.md): the studies behind these decisions
- [Work plan](../plan/world-class/README.md): the order of the work
