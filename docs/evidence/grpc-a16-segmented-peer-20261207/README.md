# Segmented native binary logs against grpcio

The native client at `ded7b6062f1a9d7f1b2bd535b786bbe4a53e8387` completed nine plaintext loopback RPCs to a grpcio 1.84.0 server. All 24 native message records matched the payloads the official server received or returned, including the captured prefix and truncation flag. The server used public generic handlers with identity serializers. Each serialized log record also decoded with protoc 35.1 and the official `GrpcLogEntry` schema at grpc/grpc-proto `813330824839bfdd3abc52f41807095c0de2ec19`. The logging implementation under test was the native client. [Observations](observations.jsonl) · [Peer and schema checks](peer.py)

Each capture limit exercised unary and two-message client-streaming calls. Both stream producers closed before their first poll. One call had no deadline and exercised the closed-upload writer. The other supplied a deadline and exercised the ordinary streaming pump. The second message used a copied protobuf tag and length, a shared two-byte segment, then three copied bytes. The grpcio server verified the exact bytes in order. The native client decoded the reply through its generated `HelloReply` type. [Native client](native.rs)

| Native capture limit | grpcio received | Logged length | Native capture | Truncated |
|---|---|---:|---|---|
| Full | `0a056162636465` | 7 | `0a056162636465` | No |
| 5 | `0a056162636465` | 7 | `0a05616263` | Yes |
| 0 | `0a056162636465` | 7 | Empty | Yes |

## Replay

The measured x86-64 Linux binary used rustc 1.100.0 and linked the compiled `pbrs-grpc` library with `tonic,tower` enabled. All calls went through the native TCP `Channel`. The library SHA-256 was `b40bdebc13f31bf54277177509eebf7f16a6038d50a99efdb2ef1460845d31af`; the driver SHA-256 was `69b75527b25d87d5530baa73a06817f735079d8f3f25729691ce36229ae9c743`. Rebuild paths may change those hashes.

Set `repo` to a checkout of the tested commit and `ev` to this evidence directory. Use the pinned CPython 3.12 grpcio wheel and put its installation on `PYTHONPATH`. Set `PROTO_INCLUDE` to the protoc 35.1 distribution's `include` directory and place its `protoc` on `PATH`. [Wheel installation and SHA-256](../grpc-a6-hedge-throttle-20261207/README.md#replay)

```sh
work=$(mktemp -d)
cp "$ev/native.rs" "$repo/Cargo.lock" "$work"
cd "$work"
cat >Cargo.toml <<EOF
[workspace]
[package]
name = "segmented-peer"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "native"
path = "native.rs"
[dependencies]
bytes = "=1.12.1"
tokio = { version = "=1.53.1", features = ["macros", "rt"] }
pbrs = { path = "$repo" }
pbrs-grpc = { path = "$repo/pbrs-grpc", default-features = false, features = ["tonic", "tower"] }
EOF
cargo +1.100.0 tree --depth=0
cargo +1.100.0 build --locked --target-dir "$work/target"
cp target/debug/native .
python3.12 "$ev/peer.py" "$repo" > observed.jsonl
diff -u "$ev/observations.jsonl" observed.jsonl
```
