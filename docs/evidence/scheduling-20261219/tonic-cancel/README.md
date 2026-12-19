# Cancel a live Tonic upload after one reply

[Client and tests](../../../../tests/interop/tonic/src/cancellation.rs) · [Four directions](focused.csv) · [All 72 cases](matrix.csv) · [Previous matrix](../readers/interop.csv) · [Debug binaries](binaries.sha256)

[Upstream](https://github.com/grpc/grpc/blob/d1487957db6658bc532b72871775148229836627/doc/interop-test-descriptions.md#cancel_after_first_response)
requires a 27,182-byte request, a 31,415-byte response and a terminal
`CANCELLED` status after client cancellation. Tonic 0.14.6 exposes no
cancel handle for an open duplex stream. Dropping its response would
also discard the status we need to check.

Test-only request middleware waits for the first verified response,
then returns an h2 CANCEL error from the still-open upload. Hyper
1.11.1 and h2 0.4.19 translate that error to a stream reset. Only
the test harness adds a direct reference to its existing h2 dependency. The
unchanged Tonic response stream must yield `CANCELLED` with a local,
user-initiated CANCEL reset in the error chain. A follow-up EmptyCall
must succeed on the same client. Neither a synthetic status nor a bare
outgoing error qualifies.

| Client to server | Prost | pbrs adapter |
| --- | --- | --- |
| Native to Tonic | Pass | Pass |
| Tonic to native | Pass | Pass |

The [Tonic harness](https://github.com/mingley/pure-protobuf/commit/a4d00040bd260f9c1d2bbd2ca654597cef68263e)
ran against native peers from 9561e101. With one attempt per case, 56
passed. The remaining 16 compression combinations were unsupported.
Only the two Tonic-client cancellation cases changed.

The [five harness tests](unit.log.gz) include an independent native
server observer. Both channels stay alive while each codec exercises
normal half-close, PROTOCOL_ERROR and CANCEL. Only the last produces
a peer reset and terminal cancellation together. Both cancellation
tests passed [100 repetitions](stress.log.gz).

## Replay

From the root with protoc on PATH, use a separate absolute build
directory. The native endpoints at a4d00040 have the same sources as
9561e101. These checks exercise plaintext interoperability.

```bash
export CARGO_TARGET_DIR=$(mktemp -d)
manifest=tests/interop/tonic/Cargo.toml
cargo test --locked --manifest-path "$manifest" --bin tonic-interop -- --test-threads=1
cargo clippy --locked --manifest-path "$manifest" --bin tonic-interop --tests -- -D warnings
cargo build --locked --manifest-path "$manifest" --bin tonic-interop
cargo build --locked -p pbrs-grpc --bin pbrs-grpc-interop-server --bin pbrs-grpc-interop-client
export MAX_ATTEMPTS=1
export GRPC_INTEROP_TONIC_BIN="$CARGO_TARGET_DIR/debug/tonic-interop"
export GRPC_INTEROP_KERNEL_SERVER="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-server"
export GRPC_INTEROP_KERNEL_CLIENT="$CARGO_TARGET_DIR/debug/pbrs-grpc-interop-client"
bash scripts/grpc-interop-tonic.sh --skip-build --cases cancel_after_first_response
bash scripts/grpc-interop-tonic.sh --skip-build
```
