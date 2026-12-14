# A6 retry throttling over loopback TCP

Each cell counts invocations of an official grpcio 1.84.0 server handler. One client channel carried all the calls within a case so the methods shared their throttling bucket. A fresh process ran each case. Both clients verified the successful protobuf replies, failure status, and server-observed `grpc-previous-rpc-attempts` (absent, then 1, 2, …). The capture covers sequential unary calls and trailers-only failures. Hedging, concurrent calls, transparent transport retries, and cross-channel sharing were outside this experiment. [Official server and client](oracle.py) · [Native client](native.rs)

The usual configuration starts with four tokens, credits 1.0 on success and selects `UNAVAILABLE` as the only retryable status. The policy limit is five total attempts, with 25 ms initial and 100 ms maximum backoff. `Plain` has no method-level policy. The failure after each setup call probes how the preceding calls changed the shared bucket. Initial sends always proceed. A6 deducts one for each qualifying failure or do-not-retry pushback, then suppresses further attempts at or below half. It credits successes across methods. [A6 throttling rules](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L170-L199)

| Case and call sequence | Native before | Native candidate | grpcio 1.84.0 |
|---|---|---|---|
| Six tokens, two repeatedly unavailable calls | 5, 5 | 3, 1 | 3, 1 |
| Drain to half, two policy successes, unavailable | 5, 1, 1, 5 | 2, 1, 1, 2 | 2, 1, 1, 2 |
| Same calls with integer-spelled ratio `1` | 5, 1, 1, 5 | 2, 1, 1, 2 | 2, 1, 1, 1 |
| Drain to half, two plain successes, unavailable | 5, 1, 1, 5 | 2, 1, 1, 2 | 2, 1, 1, 1 |
| Invalid argument, unavailable | 1, 5 | 1, 2 | 1, 2 |
| Unavailable with -1 pushback, unavailable | 1, 5 | 1, 1 | 1, 1 |
| Invalid argument with -1 pushback, unavailable | 1, 5 | 1, 1 | 1, 2 |
| Plain unavailable, policy unavailable | 1, 5 | 1, 2 | 1, 2 |
| Plain unavailable with -1 pushback, policy unavailable | 1, 5 | 1, 1 | 1, 2 |
| Six tokens, unavailable with limit two, unavailable with limit five | 2, 5 | 2, 1 | 2, 1 |
| Ratio 0.1, invalid argument, unavailable then OK, unavailable | 1, 2, 5 | 1, 2, 2 | 1, 2, 2 |

The six-token threshold stops the official client's first call on its third qualifying failure. The attempt-limit case separately shows that a qualifying failure consumes a token even when no attempts remain in that call. The native baseline was `8b95739767445025618c5c793e3d88cc6cd3918c`, built with Rust 1.100.0 and registry versions checked against that tree's lockfile. Native baseline executable SHA-256 was `e2fd36b356ceac5999db8d7398bc498107437a6376202bf8245261bd673d053a`. [Baseline attempts and statuses](baseline.jsonl) · [Official attempts and statuses](official.jsonl)

The official wheel differed from A6's all-method success and explicit refusal rules. C-core checks for a retry policy before success accounting and filters non-retryable status before reading negative pushback. Its service config parser multiplies whole tokens by 1000 only when the JSON number includes a decimal point, so the `1` control credits one milli-token per success on this wheel. The main controls used `1.0` or `0.1`. Pinned grpc-go v1.85.0-dev checks refusal before policy/status and credits a successful call on finish. The [later client replay](#compare-a-refusal-across-three-clients) checks both behaviors on the wire. [C-core decision order](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_filter_legacy_call_data.cc#L531-L593) · [C-core numeric conversion](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_service_config.cc#L68-L110) · [Go refusal and threshold](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L838-L878) · [Go success](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L1240-L1242)

The candidate matched the A6 expectation in all eleven cases, including cross-method success and explicit refusal. Each client ran 29 logical calls. The server received 91 attempts from the native baseline, 42 from grpcio and 42 from the native candidate across these independent synthetic cases. An isolated consumer built with the five finalized throttle files and the same registry versions reproduced the complete candidate log byte for byte. [Exact throttle source checksums](candidate-inputs.sha256) · [Candidate attempts and statuses](candidate.jsonl)

## Replay

Use CPython 3.12 on Linux x86-64 with the [hash-pinned grpcio wheel](../grpc-a6-pushback-20261207/README.md#replay). From the target source tree, supply the absolute evidence path if the checkout predates these files. The server compares every received protobuf request with the expected input and records previous-attempt headers and each logical call's terminal status.

```sh
evidence=$PWD/docs/evidence/grpc-a6-throttle-20261207
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py"
python3 docs/evidence/grpc-a6-pushback-20261207/build_native.py --source "$evidence/native.rs" "$work/throttle"
PYTHONPATH="$work/wheel" python3.12 "$evidence/oracle.py" "$work/throttle"
```

## Compare a refusal across three clients

At `e21b202` the native client and [grpc-go](peer.go) both reproduced
the 11 candidate rows above byte for byte. The grpcio 1.84.0 client
reproduced the original official rows. The comparison covers terminal
status codes and previous-attempt headers. Go wraps the last server error
at the attempt limit, so the driver checks the underlying status and message.

The [refusal check](refusal.py) makes one call without a method policy,
then calls a method that can recover on its second attempt. With four
tokens and `-1` pushback on the first call, only grpcio tried again on
the second call. With six tokens or without pushback, all three clients
retried once. See the [retry budget walkthrough](../../service-config.md#why-did-a-server-refusal-affect-another-method).

Run the [replay setup](#replay) first. These commands reuse the
[pinned Go module](../grpc-a2-dns-20261208/go.mod) at grpc-go
`dd51b1c90aaf`. The local run used Go 1.27.4.

```sh
(cd docs/evidence/grpc-a2-dns-20261208 && go build -mod=readonly -o "$work/go-client" "$evidence/peer.go")
export PYTHONPATH="$work/wheel"
python3.12 -B "$evidence/oracle.py" "$work/go-client" > "$work/go.jsonl"
cmp "$work/go.jsonl" "$evidence/candidate.jsonl"
python3.12 -B "$evidence/refusal.py" "$work/throttle" "$work/go-client"
```

## What changes when the retry budget is refreshed?

**The first new failure reached the server once with pbrs and three
times with grpc-go.** This held in two schedules. In one, the server
released a success before an old `DEADLINE_EXCEEDED`. In the other it
released both replies and an old `UNAVAILABLE` together. Each column
counts attempts, including the initial request.

| Call | Native, success first | Go, success first | Native, three together | Go, three together |
| --- | ---: | ---: | ---: | ---: |
| Old `DEADLINE_EXCEEDED` | 2 | 1 | 1 or 2 | 1 |
| First new `UNAVAILABLE` | 1 | 3 | 1 | 3 |
| `UNAVAILABLE` after one success | 3 | 3 | 3 minus old retries | 3 |
| Fresh `DEADLINE_EXCEEDED` after one more failure and one success | 1 | 1 | 1 | 1 |
| Last `UNAVAILABLE` | 2 | 3 | 2 | 3 |

For the group of three, the native cells give the allowed results across
response orders. Each run checks the actual counts against the
[shared balance](../../service-config.md#which-retry-policy-applies-to-calls-already-in-flight).
There is no assumption that every order occurred.

**Why the difference?** Two priming failures leave two of four tokens.
An update doubles capacity and raises the success credit from one to
three. The native channel scales the remaining balance to four of eight
and shares it with in-flight calls. At the pinned revision, grpc-go
[keeps the original budget on an active RPC](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/stream.go#L469-L474)
and [starts the new budget full](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/clientconn.go#L1143-L1151).
A credit on the old Go budget takes it to three. A failure leaves two,
exactly the threshold, so that attempt cannot retry.

### Run both checks

From the repository root at `c701097`, use Rust and Go with the
[existing module pin](../grpc-a2-dns-20261208/go.mod).

```sh
cargo test --locked -p pbrs-grpc --test service_config resolver_update_
(cd docs/evidence/grpc-a2-dns-20261208 && go test -mod=readonly -count=10 ../grpc-a6-throttle-20261207/refresh_test.go)
```

Both tests use generated clients and local TCP servers. The
[native test](../../../pbrs-grpc/tests/service_config.rs) uses Greeter
with scripted TXT answers, zero backoff and channel counters. The
[Go test](refresh_test.go) uses Health.Check with a manual resolver,
a positive 1 ms backoff and `grpc-previous-rpc-attempts` on the server.
Both remove `DEADLINE_EXCEEDED` from the updated policy and raise the
attempt cap from two to three. Go 1.27.4 and grpc-go `dd51b1c90aaf`
passed both schedules ten times. This compares retry behavior across
separate client/server pairs. Live DNS timing, mixed-language calls,
TLS and throughput need separate checks.
