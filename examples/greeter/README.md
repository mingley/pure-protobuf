# Greeter example

A complete `pbrs-grpc` service with all four call shapes. The server and
client run in one process. Put `protoc` on your `PATH`, then run these commands
from the repository root.

```sh
cargo run --locked -p pbrs-grpc-example-greeter
cargo test --locked -p pbrs-grpc-example-greeter
```

The program makes every kind of call, drains the server and prints
`hello world`. The tests also check health, reflection, interceptors,
cancellation and error details.

To write your own service from an empty directory, follow
[your first gRPC service](../../docs/guides/first-service.md).

## Find the code

| Task | Start here |
| --- | --- |
| Define messages and methods | [hello.proto](proto/hello.proto) |
| Generate messages and stubs | [Cargo.toml](Cargo.toml) and [build.rs](build.rs) |
| Run the plaintext or TLS demo | [main.rs](src/main.rs) |
| Implement the handler and call each method | [lib.rs](src/lib.rs) and the [streaming walkthrough](../../docs/guides/rpc-shapes.md) |
| Set limits, check readiness and drain active calls | [production.rs](src/production.rs) and the [TLS and mTLS recipes](../../docs/guides/production-service.md) |
| Record metrics and propagate traces | [telemetry.rs](src/telemetry.rs) and the [operations guide](../../docs/guides/operations.md#lifecycle-metrics) |

The plaintext demo binds to loopback. The TLS demos use local test
certificates and the built-in provider on x86-64 or AArch64. Before
deployment, review [transport security and resource limits](../../docs/grpc.md#tls).

## Errors and interceptors

Use `Status::from_error_details` for structured errors. The client can
receive a failure at any of these stages.

| Error source | When it runs | What happens |
|---|---|---|
| Client interceptor | Before opening an HTTP/2 stream | Rejects locally. No stream opens and no RPC admission slot is consumed. |
| Server interceptor | After headers, before the handler | Sends error trailers without reading the request body. |
| Handler | After request dispatch | Returns a status to the client in response trailers. |
| Server response interceptor | After a successful handler result | Can replace that result with a trailers-only error. |
| Response stream producer | After zero or more response messages | `StreamSender::fail` ends the stream with error trailers after queued messages. |
| Client response interceptor | After a successful receive | Can turn the received result into a failed `Call` locally. |

A peer reset can prevent queued messages or trailers from arriving.
`Outgoing::connected` reports the live socket when the client interceptor runs.
A lazy first call can report `false` even with wait-for-ready enabled. The
client waits for readiness when the `Call` is polled.

## Next steps

- [Write the four call shapes](../../docs/guides/rpc-shapes.md) step by step.
- [Prepare a service for production](../../docs/guides/production-service.md).
- [Use interceptors, metadata and credentials](../../docs/guides/interceptors.md).
