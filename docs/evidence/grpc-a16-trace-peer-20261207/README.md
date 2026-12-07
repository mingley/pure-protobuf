# A16 trace metadata across grpcio and native endpoints

In eight successful plaintext loopback unary calls, the native server logged the binary trace received from a grpcio 1.84.0 client. The native client logged the traces it received in initial headers and trailers from a grpcio 1.84.0 server. Full capture and a zero-byte header budget both preserved the complete received trace. A passive TCP relay decoded HTTP/2 headers independently of both endpoints. All 24 native header/trailer records were decoded with the official binary log schema and checked against those wire values. [Observed wire values and log entries](observations.jsonl) · [Original HTTP/2 streams and serialized log entries](records-and-wire.json.gz)

| Metadata position | Native logger | One trace supplied by grpcio, hex | Two traces supplied by grpcio, hex | Trace observed on the wire and in the native log for the pair |
| --- | --- | --- | --- | --- |
| Client request headers | Server | `00ff01` | `00ff01`, `0200` | `0200` |
| Initial response headers | Client | `00fe11` | `00fe11`, `1200` | `1200` |
| Response trailers | Client | `00fd21` | `00fd21`, `2200` | `2200` |

The single values also survived unchanged. When grpcio's public metadata list contained two entries for `grpc-trace-bin`, its outgoing HTTP/2 header block contained only the last. This pinned peer therefore exercises one received value per metadata block. Native multi-value handling has separate raw HTTP/2 [integration tests](https://github.com/mingley/pure-protobuf/blob/d1defd2bebba004c2279fa8fa527ade0c7a3d3d3/pbrs-grpc/tests/binlog.rs#L761-L829).

Each direction used a trace-only call and a second call carrying ordinary `x-*-bin` controls. With a zero-byte cap, trace-only header/trailer entries had `payload_truncated=false`. The ordinary control's key remained in the log with an empty value and `payload_truncated=true`. Under full capture the default logger masked ordinary binary metadata as `[REDACTED]`. The relay and application peers independently verified the known unmasked control bytes. The native public metadata API hid received traces and rejected attempts by either native endpoint to insert the reserved key. The test covers received wire metadata and default logging behavior. [Native public driver](native.rs) · [grpcio peer, wire decoder and record assertions](peer.py)

## Replay

The native source corresponds to `d1defd2bebba004c2279fa8fa527ade0c7a3d3d3`, built with Rust/Cargo 1.100.0 and `pbrs-grpc` features `tonic,tower`. The captured runtime archive SHA-256 is `3c171fa8537ad32c1e412ee3cc138fe9ae5a33cdf6b0aadf86a1be6e1e29140e` and the linked driver is `1d33d7d3f0009a9ba8e92eb6278e7a9a24b989a1278cd2fb1a76c4173429244f`. Compilers and build paths can affect binary hashes. Tests used CPython 3.12.14, protobuf 7.35.1, hpack 4.1.0 and protoc 35.1. The vendored schema is grpc/grpc-proto revision `813330824839bfdd3abc52f41807095c0de2ec19`. [Upstream schema](https://github.com/grpc/grpc-proto/blob/813330824839bfdd3abc52f41807095c0de2ec19/grpc/binlog/v1/binarylog.proto) · [Pinned grpcio wheel](../grpc-a6-hedge-throttle-20261207/README.md#replay)

Set `repo` to the pinned checkout and `ev` to this evidence directory. To inspect the captured records without building Rust or starting any RPCs, install the Python `protobuf==7.35.1` and `hpack==4.1.0` packages. Place protoc 35.1 on `PATH` and set `PROTO_INCLUDE` to its `include` directory.

~~~sh
(cd "$ev" && sha256sum -c SHA256SUMS)
work=$(mktemp -d)
cd "$work"
schema_root="$repo/tests/frontend_corpus/proto/grpc"
schema=grpc/binlog/v1/binarylog.proto
printf '%s  %s\n' 5e6490055ddf5836eb2e01a1423c753e51e65d1ded4e348a96b2344e07f4aa3a "$schema_root/$schema" | sha256sum -c -
protoc -I "$schema_root" -I "$PROTO_INCLUDE" --python_out=. "$schema"
gzip -dc "$ev/records-and-wire.json.gz" > capture.json
python3.12 -B "$ev/peer.py" --replay capture.json > observed.jsonl
diff -u "$ev/observations.jsonl" observed.jsonl
~~~

For live replay, add `grpcio==1.84.0`, then build the public driver in the same working directory.

~~~sh
cp "$ev/native.rs" "$repo/Cargo.lock" .
cat > Cargo.toml <<EOF_MANIFEST
[workspace]
[package]
name = "a16-trace-peer"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "native"
path = "native.rs"
[dependencies]
tokio = { version = "=1.53.1", features = ["macros", "rt"] }
pbrs-grpc = { path = "$repo/pbrs-grpc", default-features = false, features = ["tonic", "tower"] }
EOF_MANIFEST
cargo +1.100.0 tree --depth=0
cargo +1.100.0 build --locked --target-dir "$work/target"
cp target/debug/native .
python3.12 -B "$ev/peer.py" --save fresh.json > fresh.jsonl
diff -u "$ev/observations.jsonl" fresh.jsonl
~~~
