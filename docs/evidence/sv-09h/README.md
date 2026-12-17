# The deadline can expire inside a binary logger

If a synchronous sink uses up the time left on a request, the server
now skips the interceptor. A single-service listener used to run it
even though the router skipped it. Both sent `DEADLINE_EXCEEDED`.
An interceptor may perform external work, so the status alone missed
the difference.

| HTTP/2 request with 20 ms left, sink spends 21 ms | Earlier interceptor calls | Current calls | gRPC status |
| --- | ---: | ---: | ---: |
| Single service | 1 | 0 | 4 |
| Router | 0 | 0 | 4 |
| Next request on the connection, both routes | — | 1 each | 0 |

[The tests](../../../pbrs-grpc/tests/server_deadline.rs) advance Tokio's
paused clock during `ClientHeader` delivery. They verify exactly one
header and one trailer, no service entry and recovery on the same
connection. The single-service assertion failed on
[11a7f18](https://github.com/mingley/pure-protobuf/commit/11a7f18f97a633990d406f4cf8ec8de36ba7cad2).
[255b61f](https://github.com/mingley/pure-protobuf/commit/255b61fccae28eda3d030e76aaeb5ff55ca47b14)
checks expiration before the interceptor inside the binary logging branch.
Calls without logging skip that check. No throughput claim follows from
the paused-clock test.

```bash
cargo test --locked -p pbrs-grpc --test server_deadline binary_log_overrun
cargo test --locked -p pbrs-grpc --lib --test server_deadline \
  --test server_deadline_extended --test binlog --test deadline_admission \
  --test binlog_stream_sender --test hedge_binlog_order --test hostile --test rpc --test gaps
```

## Peer coverage

[The combined build at `d8f0a51`](interop.json) matched the
[previous profiles](../sv-09g/interop.json) case by case on December 17,
2026. The tests count each direction and configuration separately.
There were no failures or retries. Unsupported cases include compression
and cancellation after a first response by the Tonic client.

| Test profile | Passed | Unsupported |
| --- | ---: | ---: |
| Local and grpc-go, plaintext | 46 | 8 |
| Local and grpc-go, TLS | 46 | 8 |
| Local mTLS | 18 | 0 |
| Tonic 0.14.6 and the adapter | 54 | 18 |
| Local HTTP/2 client | 8 | 0 |
| Local HTTP/2 server | 2 | 0 |

Use the [same peer commands](../sv-09g/README.md#verify-both-routes-and-the-peers)
on `d8f0a51`. The versions were Rust 1.100.0, Go 1.25.3 and grpc-go
`dd51b1c90aaf`. The local HTTP/2 probes leave the upstream server suite
unverified. A repeat of these correctness checks does not measure RPC speed.
