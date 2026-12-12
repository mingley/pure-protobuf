# Which backend answered a hedged unary RPC?

The [Rust client](native.rs) sends one `SayHello` call to a channel
balancing two [Python gRPC servers](probe.py). The client allows two
attempts, starts the second after 500 ms if needed and treats
`UNAVAILABLE` as nonfatal. Every call returns `ok`.

The client binary log used to attribute a successful response to a server
that rejected the call. Compare the [original events](before.txt) with
the [corrected events](after.txt). The peer column identifies the server
whose TCP address the client logged. Trailer codes are in log order.

| What the first server does | Servers receiving `hello` | Peer and trailers at `4b1c951` | Peer and trailers at `466c7dd` |
| --- | --- | --- | --- |
| Answers immediately | First | First, `OK` | First, `OK` |
| Waits while the second answers | Both | Second, `OK` | Second, `OK` |
| Rejects with trailers-only `UNAVAILABLE` | Both | First, `UNAVAILABLE` then `OK` | Second, `OK` |

The Python probe checks the exact request bytes on both servers. In the
overlap case it checks that the first RPC is active when the second
arrives and ends when the second answers. The [Rust integration tests](../../../pbrs-grpc/tests/hedge_binlog_order/response.rs)
also check that ordinary headers cancel the other stream before the
winning server sends its body. They cover a fatal rejection, exhaustion,
redaction, status details, and rejection while the request is blocked
on HTTP/2 flow control.

This is a client [binary logging](https://github.com/grpc/proposal/blob/master/A16-binary-logging.md)
check over plaintext loopback. Python acts as the wire peer. Both
two-attempt cases still show duplicate client headers, messages and
half-closes. Use [attempt observers](../../service-config.md#which-server-answered-a-hedged-call)
to count attempts. These calls do not measure performance.

## Reproduce from the repository root

For a quick check of current code, run
`cargo test --locked -p pbrs-grpc --test hedge_binlog_order`.

For the full comparison, use a checkout containing both commits and
Python 3.12 with `grpcio==1.84.0`. We used Rust 1.100. The [consumer
builder](../grpc-a6-pushback-20261207/build_native.py) checks dependency
versions against each archive's lockfile. Each scenario ran three times
per revision. Each run matched the saved event lists.

```sh
set -eu
repo=$PWD
work=$(mktemp -d)
ev="$repo/docs/evidence/grpc-a16-hedge-20261212"
build="$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
for side in before after; do
    if test "$side" = before; then
        ref=4b1c9518fb33960601fed2fa0d9b6f83a4b0a236
    else
        ref=466c7dd274c83afb8b9e504322b88cc625aa6a54
    fi
    mkdir "$work/$side"
    git archive "$ref" Cargo.toml Cargo.lock README.md build.rs clippy.toml rustfmt.toml src proto vendor pbrs-grpc protobuf-tonic examples | tar -x -C "$work/$side"
    (cd "$work/$side" && python3 -B "$build" --source "$ev/native.rs" "$work/$side-client")
    for run in 1 2 3; do
        python3 -B "$ev/probe.py" "$work/$side-client" > "$work/$side.$run"
        diff -u "$ev/$side.txt" "$work/$side.$run"
    done
done
```
