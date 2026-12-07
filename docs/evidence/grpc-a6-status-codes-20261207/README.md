# Retry and hedging status codes in service config

A6 permits integer codes and case-insensitive status names in both `retryableStatusCodes` and `nonFatalStatusCodes`. The candidate accepts both forms through `Channel::service_config` and preserves the native quoted-numeric extension. [Retry validation](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#validation-of-retrypolicy) · [Hedging validation](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#validation-of-hedgingpolicy)

Each cell uses a fresh public client channel against the same grpcio 1.84.0 server implementation. The first unary attempt returns trailers-only UNAVAILABLE. A second attempt must carry `grpc-previous-rpc-attempts: 1` and receives a validated protobuf reply. **OK** means the server received exactly two attempts and the caller decoded the reply. **Rejected** means the caller reported an invalid service config and the handler received zero attempts. [Server and driver](oracle.py) · [Native public entry point](native.rs)

| Configured array element | Native at ed63149, retry / hedge | Native candidate, retry / hedge | grpc-java 1.86.0, retry / hedge | grpcio 1.84.0, retry |
|---|---|---|---|---|
| `14` | Rejected | OK | OK | Rejected |
| `"UNAVAILABLE"` | OK | OK | OK | OK |
| `"unavailable"` | Rejected | OK | Rejected | Rejected |
| `"UnAvAiLaBlE"` | Rejected | OK | Rejected | Rejected |
| `"14"` | OK | OK | Rejected | Rejected |
| `17`, `"NOT_A_CODE"`, `14.5` | Rejected | Rejected | Rejected | Rejected |

In the separate grpcio hedging control, every form reached the server once and surfaced the scripted UNAVAILABLE, including invalid values. This wheel did not apply the hedging policy in these calls. Java's parser maps numeric values through its canonical status table and uses exact enum names for strings. C-core's retry parser loads a list of strings. [Java parser](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/ServiceConfigUtil.java#L146-L183) · [C-core parser](https://github.com/grpc/grpc/blob/3252a89f10d8e92997862167ca7d095ecda85973/src/core/client_channel/retry_service_config.cc#L169-L189)

The 64 observations cover eight inputs under both policies and four client/build combinations. The native client distinguished rejection by reading the `InvalidArgument` status returned from its public channel builder. Java's builder reported an invalid default config. The grpcio retry control surfaced explicit channel creation errors through its RPC API. [Previous native](native-before.jsonl) · [Native candidate](native-after.jsonl) · [Java](java.jsonl) · [grpcio](grpcio.jsonl)

## Replay

Use the existing Java client, pinned Maven jars, grpcio 1.84.0 wheel and lock-verified standalone native build helper from the [hedging evidence](../grpc-a6-hedge-throttle-20261207/README.md#replay). The baseline native source was `ed631498399144cceff581e0c3112f9faa493771`. The candidate is `f08ad7db275d10186646b74ae6ee9bd2e8254af6`. Set `candidate` to a checkout at that revision. [Candidate source hash](candidate-source.sha256)

```sh
repo=$PWD
ev=$repo/docs/evidence/grpc-a6-status-codes-20261207
builder=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
# Set baseline to a checkout at ed63149 and work to the peer scratch directory.
(cd "$baseline" && python3 "$builder" --source "$ev/native.rs" "$work/codes-before")
(cd "$candidate" && sha256sum -c "$ev/candidate-source.sha256" && python3 "$builder" --source "$ev/native.rs" "$work/codes-after")
cd "$work"
export PYTHONPATH="$work/wheel"
export HEDGE_PEER_CP="$work/classes:$work/jars/*"
mkdir -p classes
javac -cp 'jars/*' -d classes "$repo/docs/evidence/grpc-a6-hedge-throttle-20261207/HedgePeer.java"
for client in "$work/codes-before" "$work/codes-after" java grpcio; do
    python3 "$ev/oracle.py" "$client"
done
```
