# One client log across a gRPC retry

A client can send the same message twice and report one successful call.
This [A16](https://github.com/grpc/proposal/blob/master/A16-binary-logging.md)
check compares what the server received with the events the client delivered
to its binary log sink.

The [Rust client](native.rs) sends `hello` and expects one `ok` response.
The [Python server](probe.py) verifies the exact request bytes. In the control
it answers immediately. In the retry case it rejects the first request with
a trailers-only `UNAVAILABLE` and answers the second. The policy permits two
attempts and has zero backoff.

| Case | Requests received by Python | Client messages logged | Client trailer codes |
| --- | ---: | ---: | --- |
| Direct success on both revisions | 1 | 1 | `0` |
| Recovered call [before](before.txt) at `6358126` | 2 | 2 | `14, 0` |
| Recovered call [after](after.txt) at `0a16213` | 2 | 1 | `0` |

The files use shape 0 for unary, 1 for server streaming, 2 for client
streaming and 3 for bidirectional streaming. Each of the eight cases ran
three times per revision on plaintext loopback. All three runs matched the
saved event lists. Python saw both requests on every retry.

## Reproduce from the repository root

Use Python 3.12 with `grpcio==1.84.0` and a checkout containing both Git
commits. We used Rust 1.100. The [consumer builder](../grpc-a6-pushback-20261207/build_native.py)
checks dependency versions against the archived workspace lock.

```sh
set -eu
repo=$PWD
work=$(mktemp -d)
ev="$repo/docs/evidence/grpc-a16-retry-20261212"
build="$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
for side in before after; do
    if test "$side" = before; then
        ref=635812694d906452447c6b7ee160f3da76c65663
    else
        ref=0a16213696623473bba5a480ada77b3c810bb8e5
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

For a quicker check on current source, run
`cargo test --locked -p pbrs-grpc --test policy_retry binlog::`.
The [two-backend tests](../../../pbrs-grpc/tests/policy_retry/binlog.rs)
also check the peer address on the selected response, ordinary headers
followed by an error, two consecutive rejections, metadata redaction,
status details, trace bytes, and new writes after a live replay.

This comparison covers sequential retries. See the separate [concurrent
hedging replay](../grpc-a16-hedge-20261212/README.md) for overlapping
requests and response selection. Neither measures throughput or latency.
