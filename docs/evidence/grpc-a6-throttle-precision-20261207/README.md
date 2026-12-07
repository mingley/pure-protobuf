# Decimal retry credits at the A6 throttle boundary

With `maxTokens: 4` and `tokenRatio: 0.1`, ten successful calls refund exactly one token. The earlier native client issued an additional retry when the remaining balance should be exactly half capacity. The candidate agrees with grpc-java 1.86.0 and grpcio 1.84.0 at that boundary. [A6 throttle rule](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L183-L193)

Each case starts a fresh channel. Two `UNAVAILABLE` replies with negative pushback reduce the balance from four to two. The indicated number of single-attempt calls then succeed. Finally a retryable failing call probes the bucket. Every client calls the same grpcio 1.84.0 handler over plaintext loopback TCP. The driver validates protobuf bytes or the decoded reply, final statuses and the attempt-count header from the server. The final probe allows two attempts with a 25 ms backoff. In two exploratory runs with a 1 ms backoff the grpcio client reached its deadline in the eleven-success case. A separate traced run completed both requests. These timeouts do not establish a throttle decision. The table reports the 25 ms replay and counts requests received for the final probe. [Replay driver](oracle.py)

| Successful calls × credit | Earlier native | Candidate | grpc-java | grpcio |
|---|---:|---:|---:|---:|
| 9 × 0.1 | 1 | 1 | 1 | 1 |
| 10 × 0.1 | 2 | 1 | 1 | 1 |
| 11 × 0.1 | 2 | 2 | 2 | 2 |
| 8 × 0.125 | 1 | 1 | 1 | 1 |
| 2 × 0.5 | 1 | 1 | 1 | 1 |
| 2 × 0.5004 | 2 | 2 | 1 | 1 |
| 2 × 0.501 | 2 | 2 | 2 | 2 |

In the ten-credit case, the first failed attempt of the probe reduces the balance from three to two. Repeated floating-point additions previously left a positive residual at this equality check. Exact milli-token accounting removes it. The 0.5004 case is a documented native precision extension. Two successes leave a genuine surplus and both native clients retain it. [Previous native results](native.jsonl) · [Candidate](candidate.jsonl) · [Java](java.jsonl) · [grpcio](grpcio.jsonl)

The A6 validation text requires integer capacity and specifies truncation of credit after three decimal places. Its JSON schema appendix also describes fractional capacities. C-core reads an integer capacity and truncates decimal credits. Java scales both fields into integer milli-tokens. grpc-go uses floating-point credit and capacity. This change preserves the native parser's public fractional inputs and resolver equality. [A6 validation](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L195-L199) · [A6 schema appendix](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L509-L522) · [C-core 1.84.0](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_service_config.cc#L54-L110) · [grpc-java 1.86.0](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L1482-L1513) · [grpc-go](https://github.com/grpc/grpc-go/blob/dd51b1c90aaf9b7ee0b07b1d14fa8e3a89132bef/clientconn.go#L1739-L1772)

## Replay

Use the same checked clients, Java classpath, Python wheel and build helper as the earlier qualification. The pre-fix peer has the verified runtime sources from `b30e3ea85abb5ed8ff572286d537e3b99c8d8e56`. Build a standalone client from each checkout with the same driver. The local Rust 1.100.0 dev executables had SHA256 `14959586cdbe6d7af99cea199c06ab62092d3bf5dc9b69deabb18c3df06c3404` and `dbc7ea762d8b474a44b941f59261dcc7b2f1db019d86e2fa1d42776cff339467` respectively. Local paths can affect executable hashes. Set `PYTHONPATH` to the hash-pinned wheel and run from the scratch directory containing `classes/` and `jars/`. [Peer builds and dependencies](../grpc-a6-hedge-throttle-20261207/README.md#replay) · [Changed source hashes](candidate-source.sha256)

```sh
# Start in a checkout containing this packet. Set work to the peer scratch
# directory where the Java classes, jars and grpcio wheel were prepared.
repo=$PWD
driver=$repo/docs/evidence/grpc-a6-hedge-throttle-20261207/native.rs
builder=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
ev=$repo/docs/evidence/grpc-a6-throttle-precision-20261207
git worktree add --detach "$work/pre-decimal-src" b30e3ea85abb5ed8ff572286d537e3b99c8d8e56
git worktree add --detach "$work/decimal-src" feb75775961edddba3a6fd5a8c014f7c45d1c94d
(cd "$work/pre-decimal-src" && python3 "$builder" --source "$driver" "$work/before-decimal")
(cd "$work/decimal-src" && sha256sum -c "$ev/candidate-source.sha256" && python3 "$builder" --source "$driver" "$work/after-decimal")
cd "$work/decimal-src"
cargo test --locked -p pbrs-grpc --lib --test policy_retry decimal
cargo test --locked -p pbrs-grpc --lib resolver_reuses_only_the_same_retry_throttle_parameters
cd "$work"
for client in "$work/before-decimal" "$work/after-decimal" java grpcio; do
    python3 "$ev/oracle.py" "$client"
done
```
