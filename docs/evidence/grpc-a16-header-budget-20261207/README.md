# Aggregate metadata budgets across native and grpc-java binary logs

The native candidate and grpc-java 1.86.0 wrote whole metadata entries while the sum of key and emitted value lengths fit the configured byte budget. An oversized entry was skipped, and a later smaller entry could still fit. Across 51 real loopback unary calls, the official grpc-proto schema decoded all 153 captured request-header, response-header and trailer records. Each role’s decoded contents and truncation flags matched an independent fixture calculation. A second live run reproduced every normalized record. [Serialized records](records.json.gz) · [Expected entries and byte accounting](verify.py)

| Capture limit | Native baseline | Native candidate and Java |
|---|---|---|
| Full or 23 bytes | All four application pairs | All four application pairs |
| 22 bytes | All four application pairs | The three ASCII pairs, with the entire final binary pair omitted |
| 4 bytes | All four keys, with the second value shortened | The first and third ASCII pairs |
| 0 bytes | All four keys with empty values | No ordinary application entry |

The four pairs in insertion order were `a=1` (2 bytes), `b-long=12345` (11), `c=3` (2) and `d-bin=00ff80` (8, with its three value bytes counted before base64 encoding). Native’s ordinary fixture opted in to logging sensitive values so Java and native received the same binary data for budgeting. A separate default-privacy case charged the ten-byte `[REDACTED]` marker for `d-bin`, bringing its exact budget to 30. A locally marked `x-mask=u` cost 16 bytes with redaction. At 15 it was omitted and later `z=1` fit. At 16 it was captured whole. A standalone synthetic authorization header reached the grpcio service but produced an empty native request record at cap zero with truncation false. [Native driver](native.rs) · [grpcio peer and privacy controls](native_peer.py)

The native client and server each logged the two-byte `grpc-trace-bin` received over the wire at cap zero. Request, response-header and trailer fixtures used distinct values. Java’s public `BinaryLogs.createBinaryLog` captured its application-supplied request trace and both traces received from grpcio. Java also exposed `content-type` and `grpc-accept-encoding` in its received initial metadata. Its initial-header budget was therefore exactly 94, and 93 dropped the final binary pair. At 23 the four ordinary application pairs fit, but skipping the two transport fields set Java’s truncation flag. Native omits those transport fields. [Java public logger](HeaderPeer.java) · [Java wire peer](java_peer.py) · [Official Java accounting](https://github.com/grpc/grpc-java/blob/v1.86.0/services/src/main/java/io/grpc/protobuf/services/BinlogHelper.java#L783-L814)

The A16 proposal requires a visible trace to survive outside the ordinary budget. Pinned grpc-go v1.79.2 instead retains the prefix before its first over-budget entry. A trace after that entry can be omitted, and its trailer branch does not apply the header truncation routine. These Go results come from source inspection. The live official logging peer in this screen was grpc-java. [A16](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A16-binary-logging.md) · [Go event dispatch and prefix truncation](https://github.com/grpc/grpc-go/blob/v1.79.2/internal/binarylog/method_logger.go#L84-L131)

## Replay the archived records

Set `REPO` to the repository checkout, `PROTO_INCLUDE` to protoc 35.1’s include directory, and put its `protoc` executable on `PATH`. No Java or Rust compilation is required for this check. The decoder loads the tracked `grpc.binarylog.v1.GrpcLogEntry` schema from grpc/grpc-proto `813330824839bfdd3abc52f41807095c0de2ec19`.

```sh
ev="$REPO/docs/evidence/grpc-a16-header-budget-20261207"
python3 "$ev/verify.py" "$ev/records.json.gz"
```

## Reproduce the loopback calls

Use CPython 3.12 with grpcio 1.84.0 on `PYTHONPATH`, Java 21 and Rust 1.100.0. The baseline library was built from the native runtime at `72962a5f097368509a8495f73464814fd52efb6e` with no optional features. The candidate used that runtime plus the two changed files listed in the checksum manifest and enabled `tonic,tower`. Both drivers used native TCP with identical logger and call APIs. The baseline and candidate library SHA-256 values were `8b5261a913d5cf41bff05f132a9c8b5e3cd97dd3ff43ffccfe0fa138ed136cb2` and `536d520e33c46cb68c9b557975cc4639295c5315f218e195442017f996a08aff`. Rebuilds can produce different binaries. [Source hashes](candidate-source.sha256) · [Existing grpcio wheel and Java transport pins](../grpc-a6-hedge-throttle-20261207/README.md#replay) · [Additional Java library pins](java-jars.sha256)

Run in a scratch directory. Set `base` to the `72962a5` checkout and `candidate` to [the measured metadata budget change](https://github.com/mingley/pure-protobuf/commit/13ba60a169ec3288cc1675219181a0a1b8ee28fb). The binary logger and protobuf libraries come unmodified from Maven Central. The fetch script reads its adjacent pin list.

```sh
work=$PWD
peer="$REPO/docs/evidence/grpc-a6-hedge-throttle-20261207"
python3 "$peer/fetch_java.py"
cp "$peer/fetch_java.py" "$ev/java-jars.sha256" .
python3 fetch_java.py
mkdir -p classes
javac -cp 'jars/*' -d classes "$ev/HeaderPeer.java"
export JAVA_PEER_CP="$work/classes:$work/jars/*"
builder="$REPO/docs/evidence/grpc-a6-pushback-20261207/build_native.py"
(cd "$base" && python3 "$builder" --source "$ev/native.rs" "$work/native-before")
(cd "$candidate" && sha256sum -c "$ev/candidate-source.sha256" && python3 "$builder" --source "$ev/native.rs" "$work/native-after")
python3 "$ev/java_peer.py" | python3 "$ev/decode.py" > java.jsonl
for peer in native-before native-after; do
    python3 "$ev/native_peer.py" "./$peer" | python3 "$ev/decode.py" > "$peer.jsonl"
done
python3 "$ev/verify.py"
```

A subsequent [encoder comparison](../grpc-a16-metadata-encode-20261207/README.md)
checks wire compatibility and the cost of serializing the selected pairs.

## Exact release archive at da138ab

The packaged native runtime at `da138ab2fd4d1bd4673b43ec3faaea62c573ca2e`
made 15 client calls and served seven calls against grpcio 1.84.0. All 66
official-schema records matched the earlier candidate's ordered entries and
truncation flags. The first incoming response header carried the actual
grpcio listener IP and port on all 15 native-client calls. All seven server
calls reported the peer on their request header. The uncompressed capture
SHA-256 is `555dc0ac6ecd06fdc044143f9ffdefe8b538b7da20d5e16dbe9f101e8566ca1d`.
Use the same `REPO`, `PROTO_INCLUDE` and protoc 35.1 as above for replay.

```sh
python3 -B "$ev/verify_archive.py"
```

[Captured wire records and listening ports](archive-da138ab.jsonl.gz) ·
[Address and metadata checks](verify_archive.py)

## Release archive at 6cccf5a

The replacement packaged native runtime exchanged 22 calls with grpcio
1.84.0. Its 66 binary-log entries passed decoding against the official schema.
All 15 native-client calls recorded the port on which grpcio was listening.
The earlier candidate produced the same metadata, truncation and peer placement.
[Captured records and bound ports](archive-6cccf5a.jsonl.gz) ·
[Runtime and archive hashes](../grpc-w3c-tracestate-20261207/duplicates/archive-6cccf5a.json)

```sh
python3 -B "$ev/verify_archive.py" "$ev/archive-6cccf5a.jsonl.gz"
```

## Release archive at dc94741

The same grpcio fixture completed 15 native-client calls and seven
native-server calls against the unpacked `dc94741` archive. All 66
header/trailer records passed the original byte-budget, peer and metadata
checks. Each native-client connection recorded its grpcio listener’s actual
port once. The uncompressed capture SHA-256 is
`3e266f2559943145f4597f0067673ab2d1c5d81323f9a87d49ad9b793bb6e0c1`.
[Wire records and bound ports](archive-dc94741.jsonl.gz)

```sh
python3 -B "$ev/verify_archive.py" "$ev/archive-dc94741.jsonl.gz"
```
