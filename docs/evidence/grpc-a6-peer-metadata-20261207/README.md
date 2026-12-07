# Official gRPC client retry counts in native Rust handlers

The official grpcio 1.84.0 Python client invoked the generated native Greeter over loopback TCP. The Rust unary and server-streaming handlers read `request.metadata().previous_rpc_attempts()` and independently counted entries. They returned trailers-only `UNAVAILABLE` on every attempt and added 25 ms of server pushback on the second. Both handlers recorded `None`, `Some(1)`, `Some(2)`, `Some(3)`, `Some(4)`. Both client calls finished with the expected `UNAVAILABLE` after five attempts. [Server handler](server.rs) · [Official client](client.py) · [Handler observations](observations.txt) · [A6 retry metadata](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L314-L316)

The capture used Rust 1.100.0, the repository lockfile at `1e5cf035461ad8ade81b678978338bece38d251a` and the accessor patch (SHA-256 of `pbrs-grpc/src/metadata.rs` began `f64ef6623514`). The CPython 3.12 manylinux x86-64 wheel SHA-256 was `b44f0a0fc7bc6677d38cc80bca1a32814ce6c8f200fb8b3c1a61c9d77eaefbf3`. The loopback run exercised real service handlers. A separate unit test covers both received header-map representations, an explicit zero, duplicate fields, malformed values and overflow. [Published wheel](https://pypi.org/project/grpcio/1.84.0/#files)

The handler observations also reproduced byte for byte against `5303c71`
using a standalone Cargo consumer. From the repository root, install the
pinned wheel and keep its `$work` directory. The build helper compiles the
checkout's public API and checks the consumer's dependency identities against
the workspace lockfile. [Wheel setup](../grpc-a6-pushback-20261207/README.md#replay)

```sh
evidence=docs/evidence/grpc-a6-peer-metadata-20261207
cargo test --locked -p pbrs-grpc --lib previous_rpc_attempts_reads_one_unsigned_decimal_from_received_headers
python3 docs/evidence/grpc-a6-pushback-20261207/build_native.py "$work/server" --source "$evidence/server.rs"
PYTHONPATH="$work/wheel" python3.12 "$evidence/client.py" "$work/server"
```
