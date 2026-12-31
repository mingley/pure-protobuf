# Tonic examples on pbrs-grpc

Tonic's public examples, ported to the native `pbrs-grpc` transport. Use them
to see what a move changes. They show two routes:

- **Keep the handler style.** Generate Tonic-shaped handlers with pbrs messages.
- **Keep the messages.** Use Prost messages with native clients and servers.

To stay on Tonic and change only the messages, see
[Use pbrs messages with Tonic](../../docs/guides/tonic.md).

## Run them

Each program starts a local server, checks its calls and exits. Run these from
the repository root, with `protoc` on your `PATH`.

```sh
cargo run --locked -p pbrs-grpc-example-tonic-ports --bin tonic-port-helloworld
cargo test --locked -p pbrs-grpc-example-tonic-ports --test ports
```

Zstandard compression needs Rust 1.87 or later.

```sh
cargo test --locked -p pbrs-grpc-example-tonic-ports --features zstd --test ports
```

## What the tests cover

- **Calls:** unary, streaming, RouteGuide, cancellation, compression and error
  details.
- **Connections:** TLS, Unix sockets, plaintext HTTP/2 and load balancing.
- **Middleware:** interceptors, authentication, tracing and Tower.
- **Services and codecs:** health, reflection and a custom JSON codec.

Unix sockets need a Unix system. The TLS examples use public test keys from
this repository, so supply your own credentials when you deploy.

## Find the code

- [src/lib.rs](src/lib.rs) has every implementation.
- [build.rs](build.rs) sets up both routes.

The [cross-stack tests](../../tests/interop/tonic/) check these services
against real Tonic clients and servers.

## Next steps

- [Migrate from Tonic or Prost](../../docs/guides/migration.md)
- [Compare Tonic and pbrs-grpc](../../docs/guides/comparison.md)
