# A copied timeout now applies without a second header edit

An interceptor can replace the whole request metadata map with a clone
of one it received earlier. A copied `grpc-timeout` can shorten the
current call. It cannot extend a tighter deadline or change what the
current peer originally sent.

The [test](../../../pbrs-grpc/tests/server_deadline.rs) sends a request
with a 20 ms timeout through an HTTP/2 connection and saves the received
metadata. Five milliseconds later, it replaces the metadata of an untimed
request on the same connection. The server's own limit is one second.

| Headers after replacement | Before | [After](https://github.com/mingley/pure-protobuf/commit/a088da24a4d252e85a37f7b1dd445d2ad7adbd2b) |
| --- | ---: | ---: |
| Unedited clone | 1 s | 20 ms |
| Clone plus `x-control` | 20 ms | 20 ms |

Both single-service and router tests reproduced the difference on
[the earlier runtime](https://github.com/mingley/pure-protobuf/commit/a332b64237f135a716f9e9af3102ce1a24ef0b25).
Both now measure the deadline from the second request's acceptance.
The peer timeout remains absent. Advancing the paused clock 21 ms
drops the handler, returns status 4 and leaves the sole permit available
for another request.

The [RPC](../../../pbrs-grpc/src/server/rpc.rs) remembers mutable access
even if the replacement map has never been edited. Requests without that
access reuse the peer timeout parsed at admission. Compression handling
is unchanged. The [earlier instruction measurements](../sv-09f/README.md)
predate this change. No new throughput or latency claim follows from it.

## Verify both routes and the peers

[Case results](interop.json) at [fed8b67](https://github.com/mingley/pure-protobuf/commit/fed8b677621fb474757a6a550a112f403c574336)
match [SV-09f](../sv-09f/interop.json) by peer, direction, transport, case
and outcome. Counts include repeats across directions. No case failed
or required a retry. The unsupported cases include compression and Tonic
client cancellation after the first reply.

| Profile | Passed | Unsupported |
| --- | ---: | ---: |
| Self and grpc-go, plaintext | 46 | 8 |
| Self and grpc-go, TLS | 46 | 8 |
| Self only, mutual TLS | 18 | 0 |
| Tonic 0.14.6 and adapter, plaintext | 54 | 18 |
| Local HTTP/2 client checks | 8 | 0 |
| Local HTTP/2 server checks | 2 | 0 |

From the repository root use Rust 1.100.0, Go 1.25.3, the pinned Go
interop binaries and the workspace dependencies. The four integration
suites below passed 63 tests. The first command runs the two focused
tests alone. For the peer checks, we reused the test-profile binaries
and set `GRPC_INTEROP_GO_BIN_DIR` to the directory of the pinned Go
binaries. Omit `--skip-build` to build peers through the scripts.

```bash
export CARGO_TARGET_DIR="$(pwd)/target"
cargo test --locked -p pbrs-grpc --test server_deadline cloned_metadata
cargo test --locked -p pbrs-grpc --test hostile --test server_deadline --test rpc --test gaps
cargo build --locked --manifest-path tests/interop/tonic/Cargo.toml --profile test --target-dir "$CARGO_TARGET_DIR"
export GRPC_INTEROP_TONIC_BIN="$CARGO_TARGET_DIR/debug/tonic-interop"
export GRPC_HTTP2_CLIENT="$CARGO_TARGET_DIR/debug/pbrs-grpc-http2-client"
export GRPC_INTEROP_KERNEL_SERVER="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-server"
export GRPC_INTEROP_KERNEL_CLIENT="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-client"
bash scripts/grpc-interop.sh --skip-build
bash scripts/grpc-interop.sh --skip-build --use-tls
bash scripts/grpc-interop.sh --skip-build --use-mtls --self-only
bash scripts/grpc-interop-tonic.sh --skip-build
bash scripts/grpc-http2-interop.sh --skip-build
bash scripts/grpc-http2-server-interop.sh --skip-build --skip-upstream
```
