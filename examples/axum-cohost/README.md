# Serve gRPC and HTTP on one port

This example serves an Axum `/ready` route and a gRPC Greeter on
`127.0.0.1:50051`, with gRPC health checks and reflection. The native router
becomes a Tower service, and `tonic_web::GrpcWebLayer` adds gRPC-Web.

## Run it

Start the server from the repository root, with `protoc` on your `PATH`. It
runs until you stop it.

```sh
cargo run --locked -p pbrs-grpc-example-axum-cohost
```

Call both sides from another terminal.

```sh
curl http://127.0.0.1:50051/ready
grpcurl -plaintext 127.0.0.1:50051 list
grpcurl -plaintext -d '{"name":"Ada"}' 127.0.0.1:50051 helloworld.Greeter/SayHello
```

`/ready` always returns `ok`. Connect real readiness logic before you deploy
something based on this example.

## How it works

- [src/main.rs](src/main.rs) builds the combined service.
- [tests/grpc_web_http1.rs](tests/grpc_web_http1.rs) sends gRPC-Web over
  HTTP/1.1 with a raw client. Run it with
  `cargo test --locked -p pbrs-grpc-example-axum-cohost`.

Axum accepts HTTP/1.1 here. The native `pbrs-grpc` listener
[speaks only HTTP/2](../../docs/decisions/http1-grpc-web.md).

## Next steps

- [Use Tower and custom codecs](../../docs/grpc.md#message-codecs-and-tower-integration)
- [Report health and readiness](../../docs/guides/operations.md#health-checks)
