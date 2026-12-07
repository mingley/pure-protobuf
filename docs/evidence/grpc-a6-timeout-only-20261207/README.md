# Per-attempt timeouts with an empty retry status list

A client can use an explicitly empty `retryableStatusCodes` array with `perAttemptRecvTimeout` to replace an attempt that receives no response while passing an ordinary peer error through immediately. The native baseline rejected that configuration before dispatch. A6 requires a nonempty status list for its base policy. The timeout-only form comes from SDK extensions to that policy. [A6 validation](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#retry-policy-validation) · [C-core validation](https://github.com/grpc/grpc/blob/v1.84.0/src/core/client_channel/retry_service_config.cc#L161-L204) · [Java validation](https://github.com/grpc/grpc-java/blob/v1.86.0/core/src/main/java/io/grpc/internal/ManagedChannelServiceConfig.java#L331-L345)

Every case used a fresh plaintext connection to a grpcio 1.84.0 server. It verified the protobuf payload and recorded the `grpc-previous-rpc-attempts` header. For the stalled case it withheld ordinary response headers, waited for the caller to cancel or an 800 ms fallback, then returned UNAVAILABLE. Every replacement attempt received the same payload and an OK reply. The service config allowed two total attempts with 5 ms backoff and a 150 ms per-attempt timeout. These are behavioral observations. They do not measure timer precision. [Wire oracle](oracle.py)

| Client | Empty list, stalled first attempt | Empty list, prompt UNAVAILABLE | Listed UNAVAILABLE, prompt failure |
|---|---|---|---|
| Native baseline | Rejected before dispatch | Rejected before dispatch | 2 attempts, OK |
| Native candidate | 2 attempts, OK | 1 attempt, UNAVAILABLE | 2 attempts, OK |
| grpcio 1.84.0, experimental hedging enabled | 2 attempts, OK | 1 attempt, UNAVAILABLE | 2 attempts, OK |
| grpcio 1.84.0, default experiment settings | Rejected before dispatch | Rejected before dispatch | 2 attempts, OK |
| grpc-java 1.86.0 | 1 attempt, UNAVAILABLE at fallback | 1 attempt, UNAVAILABLE | 2 attempts, OK |

All five profiles rejected an empty list without a per-attempt timeout and rejected a malformed status list. Only grpcio with `grpc.experimental.enable_hedging=1` also accepted an omitted status list. Its replacement carried `1` after a first attempt with no previous-attempt header. Java requires the field and accepted the explicit empty array in this configuration. After the server withheld headers, Java waited for the ordinary server failure in this run. [grpcio default](grpcio-default.jsonl) · [grpcio with experiment](grpcio-enabled.jsonl) · [Java](java.jsonl) · [Java field parsing](https://github.com/grpc/grpc-java/blob/v1.86.0/core/src/main/java/io/grpc/internal/ServiceConfigUtil.java#L171-L176)

## Native source identity

The baseline used the unchanged transport/parser source at `c952272e4878541027c279e0a6845b0cd8f5083b`; the `tonic,tower` library was the one locally exercised at `ded7b60`. The candidate included the timeout-only parser change and concurrent A16 metadata-logging changes. SHA-256 for the baseline library was `b40bdebc13f31bf54277177509eebf7f16a6038d50a99efdb2ef1460845d31af`. Candidate library SHA-256 was `3c171fa8537ad32c1e412ee3cc138fe9ae5a33cdf6b0aadf86a1be6e1e29140e`. The direct-linked driver hashes were `def4be6f1a89d553e9cd35a1afa91b3a6ccd916e40ff133504156c2ab89f7020` and `c161f32dab4d83782d8b3506281068c921b7520504af7a63a4ac9e7b9ee5dfab`, respectively. Each of the five profiles produced the same six records in two runs. [Baseline](native-before.jsonl) · [Candidate](native-after.jsonl) · [Candidate sources](candidate-source.sha256)

## Replay

Use CPython 3.12, grpcio 1.84.0, grpc-java 1.86.0, Rust 1.100.0, and the Linux x86-64 wheel and Java jar pins from the hedging peer screen. Set `PYTHONPATH` to the installed wheel and `HEDGE_PEER_CP` to the compiled HedgePeer classes and dependency jars. Set `repo` to the checkout containing this evidence, `work` to a scratch directory, and `base` and `candidate` to the two runtime checkouts. [Peer setup and SHA-256s](../grpc-a6-hedge-throttle-20261207/README.md#replay) · [Native driver](../grpc-a6-status-codes-20261207/native.rs) · [Java driver](../grpc-a6-hedge-throttle-20261207/HedgePeer.java)

```sh
ev="$repo/docs/evidence/grpc-a6-timeout-only-20261207"
driver="$repo/docs/evidence/grpc-a6-status-codes-20261207/native.rs"
build="$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py"
(cd "$base" && python3 "$build" --source "$driver" "$work/native-before")
(cd "$candidate" && python3 "$build" --source "$driver" "$work/native-after")
for peer in "$work/native-before" "$work/native-after" java grpcio-default grpcio-enabled; do
    label=$(basename "$peer")
    python3 "$ev/oracle.py" "$peer" > "$work/$label.jsonl"
    diff -u "$ev/$label.jsonl" "$work/$label.jsonl"
done
```
