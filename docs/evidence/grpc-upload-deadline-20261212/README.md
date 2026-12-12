# Did the client cancel the upload or did the server return a deadline error?

**GF-07l · December 12, 2026.** Direct client-streaming and bidirectional
calls could report two local deadline cancellations for a server error
even with no client timeout. The fix preserves the returned status and
changes the lifecycle observations. [Reading the result](../../service-config.md#did-the-upload-time-out-on-this-client)

## Public client against grpcio

The [native client](native.rs) sends one `HelloRequest` and closes its
sender. The [grpcio 1.84.0 server](probe.py) checks the exact protobuf
bytes and aborts the call with `DEADLINE_EXCEEDED` and the message
`deadline exceeded`. Each row ran three times per revision without
a retry policy. Each run reached the handler once with one request.

| Upload | Server sent initial metadata | Where the error appeared | [Cancellations before](before.jsonl) | [After](after.jsonl) |
| --- | --- | --- | ---: | ---: |
| Client-streaming | No | Awaiting the call | 2 | 0 |
| Client-streaming | Yes | Awaiting the call | 2 | 0 |
| Bidirectional | No | Awaiting the call | 2 | 0 |
| Bidirectional | Yes | Reading the stream | 0 | 0 |

The original client at [`099ca40`](https://github.com/mingley/pure-protobuf/commit/099ca407ed6e2841f0932e5782d0bcc0fb6966dd)
used the status code alone to report a client deadline for both the
attempt and the call. [The fix](https://github.com/mingley/pure-protobuf/commit/2603a8fbfb3e0487d70328c72022f7bf1deab3b5)
checks the status origin and whether the local deadline has expired.
Explicit caller cancellation retains precedence.

The [lifecycle tests](../../../pbrs-grpc/tests/telemetry.rs) use a
paused Tokio clock and an HTTP/2 peer. Both upload shapes receive the
same status and message from four sources. A real five-second client
timeout produces a cancellation callback for the attempt and another
for the call. Prompt `StreamSender::fail` errors and peer rejections,
with and without initial headers, produce neither. The attempt and
call both end with status 4 except when the bidi call already returned
a stream. In that case they end successfully and the reader reports
status 4.

The [A6 commitment rules](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#when-retries-are-valid)
explain why initial metadata matters. The [A16 logging format](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A16-binary-logging.md#log-format)
distinguishes a trailer from a cancellation. The client binary log
contained exactly one status-4 trailer and no `Cancel` event in every
grpcio case, before and after. These checks do not establish full A16
coverage. The lifecycle callback counts describe this Rust implementation.

## Reproduce

Use a clone containing this evidence and both commits. We used Rust 1.100.0 and Python 3.12.14
with `grpcio==1.84.0`. From the repository root run the following.
The [builder](../grpc-a6-pushback-20261207/build_native.py) checks the
standalone consumer against the workspace lock.

```sh
set -eu
repo=$PWD
work=$(mktemp -d)
ev=$repo/docs/evidence/grpc-upload-deadline-20261212
build=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
mkdir "$work/base" "$work/fixed"
git archive 099ca407ed6e2841f0932e5782d0bcc0fb6966dd Cargo.toml Cargo.lock README.md build.rs clippy.toml rustfmt.toml src proto vendor pbrs-grpc protobuf-tonic examples | tar -x -C "$work/base"
git archive 2603a8fbfb3e0487d70328c72022f7bf1deab3b5 Cargo.toml Cargo.lock README.md build.rs clippy.toml rustfmt.toml src proto vendor pbrs-grpc protobuf-tonic examples | tar -x -C "$work/fixed"
(cd "$work/fixed" && sha256sum -c "$ev/candidate-source.sha256")
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
(cd "$work/base" && python3 -B "$build" --source "$ev/native.rs" "$work/before")
(cd "$work/fixed" && python3 -B "$build" --source "$ev/native.rs" "$work/after")
for side in before after; do
    for run in 1 2 3; do
        python3 -B "$ev/probe.py" "$work/$side" > "$work/$side.$run"
        diff -u "$ev/$side.jsonl" "$work/$side.$run"
    done
done
```

The focused check on the fix revision is
`cargo test --locked -p pbrs-grpc --test telemetry upload_deadline_`.
The telemetry suite passed on Rust 1.85 and 1.100. The repository's
[interop harness](../../../scripts/grpc-interop.sh) passed 18 native
cases and 14 in each direction against grpc-go `dd51b1c90aaf` over
both plaintext and TLS. Four compression cases per Go direction
remained unsupported. The 18 native mTLS cases passed separately.

## What remains

Test a queued trailers-only rejection racing a send failure separately.
Check whether the binary logger drops the winning peer trailer. Also
test a sender error selected just before a slow logging callback crosses
the deadline. This probe covers ordinary direct uploads. Retry-policy
uploads, hedges, server telemetry, throughput and latency need separate
evidence.
