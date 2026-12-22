# HTTP/2 control frame errors

[Failing checks](red.txt) · [Passing checks](focused.txt) · [Test counts](tests.csv) · [Interoperability](interop.csv)

Both endpoints used to report `PROTOCOL_ERROR` for every invalid
SETTINGS or PING payload. The [decoder](https://github.com/mingley/pure-protobuf/commit/44a9faae56fb6ea95b30c313eb685698d9f66859)
now returns the connection error directly. The frame reader preserves
that reason when it initiates GOAWAY.

| Input | Reason | RFC 9113 |
|---|---|---|
| SETTINGS payload length not divisible by six, or ACK with a payload | `FRAME_SIZE_ERROR` (6) | [6.5](https://www.rfc-editor.org/rfc/rfc9113#section-6.5) |
| Initial stream window above 2³¹−1 | `FLOW_CONTROL_ERROR` (3) | [6.5.2](https://www.rfc-editor.org/rfc/rfc9113#section-6.5.2) |
| PING payload length other than eight | `FRAME_SIZE_ERROR` (6) | [6.7](https://www.rfc-editor.org/rfc/rfc9113#section-6.7) |
| Nonzero stream ID or out-of-range maximum frame size | `PROTOCOL_ERROR` (1), unchanged | [6.5](https://www.rfc-editor.org/rfc/rfc9113#section-6.5), [6.7](https://www.rfc-editor.org/rfc/rfc9113#section-6.7) |

The tests check fragmented reads in the frame decoder and the
connection error returned by the client. The server test reads the final GOAWAY before EOF and checks
that a new connection can still make an RPC. Maximum frame sizes
16,384 and 16,777,215 receive ACKs. The adjacent values fail. The
maximum initial window and an eight-byte PING still work.

## Checks

The native selection passed 2,414 tests across 14 targets. The
all-feature library passed 1,187. Clippy with all features and
formatting passed. Run these from the tested checkout with `d` pointing
to this report's absolute directory.

```bash
export RUST_TEST_THREADS=1 PBRS_VARINT_BULK_N=500000
mapfile -t targets < <(awk -F, '$1=="native" && $2!="pbrs_grpc"{print "--test";print $2}' "$d/tests.csv")
cargo test --locked -p pbrs-grpc --lib "${targets[@]}" -- --test-threads=1
cargo test --locked -p pbrs-grpc --all-features --lib -- --test-threads=1
cargo clippy --locked -p pbrs-grpc --all-features --lib --tests -- -D warnings
cargo fmt --all -- --check
```

Run the first test command at [872836ee](https://github.com/mingley/pure-protobuf/commit/872836ee42ba64f6e3b3b196af0db2b56431c00b)
with `--lib control_frame_reasons` or `--test hostile control_frames::`
in place of the target list to reproduce the two failures.

## Interoperability

With [these peers](binaries.sha256) the 190 case outcomes match the
[previous revision](../registration-20261220/checks.md#interoperability)
exactly. The Go and Tonic suites passed 148 cases. They identify another
32 compression cases as unsupported. The ten local HTTP/2 checks and
the [retry tests](retry.txt) passed. Repeat the previous revision's
[peer commands](../registration-20261220/checks.md#replay) at 44a9faae5.

The original [Go probes](upstream.json) still report **framing 5/6
and TLS 0/3** on a clean build. The [framing log](framing-go.log)
shows EOF for the undersized maximum frame setting. The [TLS log](tls-go.log)
records an unexpected ALPN alert, contradictory version bounds in
the Go client and a successful connection with TLS 1.3 still enabled.
The last case does not log the negotiated version.

The [independent exchange](wire.txt) used the exact server binary
built by the upstream runner. Plaintext and both TLS versions saw a
`PROTOCOL_ERROR` GOAWAY followed by EOF for 16,383 and an ACK for
16,384. Both TLS versions negotiated `h2` and rejected `h2c` with
`no_application_protocol`. See the [pinned parser and TLS expectations](../registration-20261220/checks.md#original-upstream-probes).
Neither upstream profile qualifies.

Run the [original probe setup](../../../tests/interop/README.md)
in a clean checkout with the pinned gRPC sources, then compare these
two outputs. The upstream command currently exits 1.

```sh
python3 -B scripts/grpc-http2-upstream-server-interop.py --log-dir "$(mktemp -d)"
python3 -B "$d/../registration-20261220/wire.py" target/debug/pbrs-grpc-interop-server
```
