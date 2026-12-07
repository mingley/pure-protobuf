# Rich gRPC status across a grpcio TCP peer and a native Greeter client

An ordinary unary failure had outer status `PERMISSION_DENIED` (7) and message
`outer` in all eight cases. One grpcio server returned each fixture to the
generated native `GreeterClient::say_hello` and the public Python client. Both
clients preserved the outer status and the original supplied bytes. Native
`Status::rpc()` verifies the embedded code when a peer supplies rich details.
The wire protocol requires consumers to check that an embedded status code
agrees with the outer code. [gRPC HTTP/2 status rules](https://github.com/grpc/grpc/blob/v1.84.0/doc/PROTOCOL-HTTP2.md#L119-L122)

| Trailer | Native typed result | grpcio-status typed result |
| --- | --- | --- |
| Code 7, message `outer`, one Any | 7, `outer`, one Any | Same |
| Code 14, message `outer`, one Any | INTERNAL | ValueError |
| Absent | Synthesized 7, `outer`, no details | None |
| Malformed protobuf (`0a`) | INTERNAL | DecodeError |
| Code 7, message `inner`, one Any | 7, `inner`, one Any | ValueError |
| Omitted code or explicitly encoded zero, message `outer`, one Any | INTERNAL | ValueError |
| Present, zero-length binary value | INTERNAL | ValueError |

All sixteen calls passed with trailers-only errors. Repeating them with ordinary
response headers before the trailers produced identical records. The baseline also
reproduced with either response form.

The last row has a present trailer containing a valid default protobuf.
Its typed code is zero. Python’s raw trailers distinguish a present empty
value from absence, and native `Status::details()` returns an empty byte slice
in both cases. Within `google.rpc.Status`, the proto3 `int32 code` field has
implicit presence. Parsing produces the same message for omitted code and an
explicitly encoded zero. [Google status schema](https://github.com/googleapis/googleapis/blob/5d2a5100759be0b6fe5a1d3ce5e025d53d8283f4/google/rpc/status.proto#L35-L48)

In this TCP run grpcio preserved the received outer status even when its
separate typed helper threw. Java’s typed helper also validates the code,
uses the embedded message text after a match and synthesizes a status when
details are absent. Go checks on stream completion, returns INTERNAL for a
code mismatch and falls back to the outer status for missing or malformed
details. Java and Go are source comparisons here. [grpcio-status 1.84.0](https://github.com/grpc/grpc/blob/v1.84.0/src/python/grpcio_status/grpc_status/rpc_status.py#L44-L60)
· [grpc-java 1.86.0](https://github.com/grpc/grpc-java/blob/v1.86.0/protobuf/src/main/java/io/grpc/protobuf/StatusProto.java#L164-L182)
· [grpc-go 1.79.2 status construction](https://github.com/grpc/grpc-go/blob/v1.79.2/internal/status/status.go#L45-L68)
· [grpc-go HTTP/2 call site](https://github.com/grpc/grpc-go/blob/v1.79.2/internal/transport/http2_client.go#L1536-L1544)

## Replay

From the repository root, use Python 3.12, the project Rust toolchain, protoc
and the locked Cargo dependencies. The Python package pins select the same
official wheels as the recorded run. Each invocation performs sixteen real
loopback RPCs, checks their count and asserts every result.

```sh
repo=$PWD
fixture="$repo/docs/evidence/grpc-rich-status-20261207"
work=$(mktemp -d)
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install -r "$fixture/requirements.txt"
python3 "$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py" \
    --source "$fixture/native.rs" "$work/native"
"$work/venv/bin/python" "$fixture/peer.py" "$work/native" > "$work/after.jsonl"
diff -u "$fixture/after.jsonl" "$work/after.jsonl"
"$work/venv/bin/python" "$fixture/peer.py" --initial-headers "$work/native" > "$work/after-open.jsonl"
diff -u "$fixture/after.jsonl" "$work/after-open.jsonl"
```

Build the same probe from an earlier checkout and pass `--baseline` to the
Python command to check the [before results](before.jsonl). The baseline
`status.rs` matches commit `ef55ff1be55fdbbb393ad89d677a1741c4ecb466`.
Its cached library SHA-256 is
`04697a737dab93bb68be31c735e85e6ae1b1cde8ae897fc024cb81637c68ea9b`.
The [fixed results](after.jsonl) at [e66ed44](https://github.com/mingley/pure-protobuf/commit/e66ed4448e263eba1561019cd12be487f82a9d9d)
use the same eight server fixtures and the same public client APIs. The library SHA-256 is
`2b244767660131eb2b80f85e297f9edfefc85406f8af67089cec159111c727a7`.
Each JSONL row preserves the raw bytes separately from the typed outcome.

## Release archive at 6cccf5a

The replacement `6cccf5a` archive also completed all 32 calls. Each
header phase reproduced the existing 16-row [wire and API results](after.jsonl)
byte for byte. [Default archive identity and peer cases](../grpc-w3c-tracestate-20261207/duplicates/archive-6cccf5a.json)

## Release archive at dc94741

The unpacked `pbrs-grpc 0.1.3` archive exchanged 32 loopback calls with
grpcio 1.84.0. Both client implementations covered eight cases in each
response shape, including ordinary initial headers and trailers-only
errors. Both captures matched the [expected observations](after.jsonl)
byte for byte. The archive SHA-256 is
`839afca0eaf4db12325b542c4fa52c80a58146361685b5c499acebad858762f7`.
