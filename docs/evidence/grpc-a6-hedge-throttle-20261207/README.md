# A6 hedging throttle on a real unary channel

Nine loopback cases use the public native client and the official Java client against the same grpcio 1.84.0 server. A second method with an ordinary retry policy reveals the surviving token count without reading the client implementation. For four starting tokens, two eligible failures reach half and prevent further attempts. The first attempt of the next call still goes out. [A6 threshold, qualifying failures and outstanding attempts](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L170-L193) · [Pushback](https://github.com/grpc/proposal/blob/6342be729b96478a2897ceb208a8cddcd832a17b/A6-client-retries.md#L201-L210)

Counts are server-handler entries per logical call. Each row starts a fresh client channel. Unless indicated, the first call has a hedging policy and the second has an ordinary retry policy returning only `UNAVAILABLE`. Failure responses are trailers-only except in the committed case. [Server and service config](oracle.py) · [Native client](native.rs) · [Java client](HedgePeer.java)

| Cases | Native at 6efb67c | Native candidate | grpc-java 1.86.0 |
|---|---|---|---|
| Two consecutive all-`UNAVAILABLE` hedged calls | 4, 4 | 2, 1 | 2, 1 |
| Fatal `INVALID_ARGUMENT`, then probe | 1, 1 | 1, 2 | 1, 2 |
| Same fatal error with –1 ms refusal, then probe | 1, 1 | 1, 1 | 1, 1 |
| Nonfatal `UNAVAILABLE` with –1 ms refusal, then probe | 1, 1 | 1, 1 | 1, 1 |
| Two eligible failures, second with 25 ms pushback, then OK, then probe | 3, 3 | 3, 2 | 3, 2 |
| Second hedge wins, first sees cancellation, then probe | 2, 2 | 2, 2 | 2, 2 |
| Initial metadata commits the call before `UNAVAILABLE`, then probe | 1, 1 | 1, 1 | 1, 2 |
| First attempt held open, second hits half | 2, deadline | 2, deadline | 2, unavailable |
| First attempt held open, second refuses, bucket still above half | 2, deadline | 2, deadline | 2, deadline |

In the recovered row six tokens fall to four, then the successful reply adds 0.1. The next probe's first failure leaves 3.1, allowing one retry. Without success credit the probe stops at three. The winner-cancellation case includes `CANCELLED` in its nonfatal set and waits for the server to observe the cancelled losing request before answering the probe. In the last two rows the first server handler stays alive until its client closes it. The second waits for proof that the first is open before returning its error. The refusal permits four total attempts in the config. Only two arrived. Each replay checks method identity, binary request and response, and the complete per-call sequence of `grpc-previous-rpc-attempts` values. [Native baseline observations](baseline.jsonl) · [Native candidate](candidate.jsonl) · [Java](java.jsonl)

Java's throttle debits eligible failed attempts and explicit refusals. Its winning stream credits ordinary response headers and skips the hedging decision once committed. If a nonfatal failure drops the bucket to half before commitment, its decision can commit that failure even with another request outstanding. Native waits for the outstanding request as specified by A6. Java's code also changes positive pushback on an eligible nonfatal failure to zero. This screen checked attempt counts and final statuses, with no pushback timing measurements. [Java decision](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L1110-L1126) · [Java commitment](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L899-L914) · [Active attempts](https://github.com/grpc/grpc-java/blob/fe53026753123bb8af455235bb5b2ad4d88611c4/core/src/main/java/io/grpc/internal/RetriableStream.java#L995-L1018)

The public grpcio 1.84.0 client made a single request on the hedged method in every applicable case, even when the next hedged attempt would have recovered. Ordinary retries worked on the separate probe. The three overlap cases require a second hedged attempt, so they were omitted for this client. [grpcio observations](grpcio.jsonl)

## Replay

Use Linux x86-64 with CPython 3.12, JDK 21, the repository Rust toolchain and protoc. Run from a checkout containing this packet. The worktrees below pin the native baseline and the shipped fix. The native driver verifies registry inputs against each checkout's workspace lock. The local dev-profile executables had SHA256 `d92b20f709ea0179da11bf0ba9d105bbb44e23e2b21ff82e5b37d640d407363b` and `14959586cdbe6d7af99cea199c06ab62092d3bf5dc9b69deabb18c3df06c3404` respectively. Compiler and checkout paths can change executable hashes. [Changed candidate source hashes](candidate-source.sha256) · [Java dependency hashes](java-jars.sha256) · [grpcio wheel](https://pypi.org/project/grpcio/1.84.0/#files)

```sh
repo=$PWD
ev=$repo/docs/evidence/grpc-a6-hedge-throttle-20261207
work=$(mktemp -d)
printf '%s\n' 'grpcio==1.84.0 --hash=sha256:b44f0a0fc7bc6677d38cc80bca1a32814ce6c8f200fb8b3c1a61c9d77eaefbf3' > "$work/requirements.txt"
python3.12 -m pip install --no-deps --only-binary=:all: --require-hashes --target "$work/wheel" -r "$work/requirements.txt"
export PYTHONPATH="$work/wheel"
git worktree add --detach "$work/baseline-src" 6efb67c67a7bc32fb32e82a23a32b729a49d8b8f
git worktree add --detach "$work/candidate-src" 317f75a8e2884ead460cba624fb47dbe6592e9d3
build=$repo/docs/evidence/grpc-a6-pushback-20261207/build_native.py
(cd "$work/baseline-src" && python3 "$build" --source "$ev/native.rs" "$work/baseline")
(cd "$work/candidate-src" && sha256sum -c "$ev/candidate-source.sha256" && python3 "$build" --source "$ev/native.rs" "$work/candidate")
cd "$work"
python3 "$ev/fetch_java.py"
mkdir classes
javac -cp 'jars/*' -d classes "$ev/HedgePeer.java"
for client in "$work/baseline" "$work/candidate" java grpcio; do
    python3 "$ev/oracle.py" "$client"
done
```

The 750 ms hedge delay allows intentional overlap in held-call cases. An exploratory Java run started a cold channel with a 250 ms hedge delay. Three initial-call attempts arrived before subsequent sends were suppressed, with request headers arriving in the order absent, 2, 1. A fresh logical call still sent once. The tabulated Java replay explicitly waits for channel readiness. [Cold-channel observation](java-cold-threshold.jsonl) The deterministic Rust regression uses a 60-second hedge delay and immediate server failures to isolate throttle accounting from timer-driven sends. These are functional observations over plaintext TCP. They do not measure service times or compare performance.
