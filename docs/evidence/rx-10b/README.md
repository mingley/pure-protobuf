# Where does a four-reply gRPC call wait?

**RX-10b · local diagnostic · December 12, 2026.** The native server received
one wake request per RPC when its queue could hold the whole burst. A
one-slot queue raised that count to four. Both clients then needed two wake
requests to finish reading the body. This makes queue depth worth controlling
before comparing servers.

A wake request asks the executor to poll a future again. Several requests can
coalesce. These counts cannot establish a speedup, CPU cost or context-switch
count. For timing under load, see [the separate client comparison](../grpc-client-four-reply-20261211/README.md).

## Reproduce the check

From the repository root, print the [saved counts](results.json) with Python 3.9 or newer.

```sh
python3 -B docs/evidence/rx-10b/report.py
```

To run both generated clients against a local native server, use Bash, the
repository Rust toolchain and `protoc`. The test starts its own listener.
No running service or external peer is required.

```bash
set -o pipefail
cargo test --locked --manifest-path rpc-bench/Cargo.toml --bin rpc-bench \
  --features copy-counts native_prost::wakes:: -- --nocapture |
  python3 -B docs/evidence/rx-10b/report.py --stdin
```

Read each triple as **callbacks / pending polls / control pending polls** per
RPC. For example, `4/4/4` means four wake requests, four polls that returned
`Pending` and four pending polls in the separate run with the original waker.
A zero is a measured count. The control's callback field is `null` because
the original waker is never intercepted.

## What the probe observed

Each cell below reports mean wake requests per measured RPC. All three fresh
runs agreed. Pending polls matched between the original and forwarding wakers
in every cell. They also happened to equal the callback counts here.

| Producer | Queue slots | Client | Native server call | Client through headers | Client body through EOF |
| --- | ---: | --- | ---: | ---: | ---: |
| Burst | 8 | Native | 1 | 1 | 0 |
| Burst | 8 | Tonic | 1 | 2 | 0 |
| Burst | 1 | Native | 4 | 1 | 2 |
| Burst | 1 | Tonic | 4 | 2 | 2 |
| 10 ms between replies | 8 | Native | 5 | 1 | 4 |
| 10 ms between replies | 8 | Tonic | 5 | 2 | 4 |

- **Server call** covers the [generated service](../../../rpc-bench/src/native_prost/wakes.rs#L108)
  through the response drain. The separately spawned application producer and
  outer connection driver have their own wakers outside this counter.
- **Client through headers** covers the generated call, including readiness
  and request submission, until it returns the response. The extra Tonic wake
  isn't localized to a particular operation.
- **Client body** covers the four decoded replies and the final read that
  checks gRPC status. Zero here means the reads were ready when polled.
  It says nothing about work in the HTTP/2 driver.

## Scope and checks

The [probe source](https://github.com/mingley/pure-protobuf/commit/1fa75bf409c592d531f94997da554a3f43b46869)
uses the [native load service](../../../rpc-bench/src/native_prost.rs) and
the two generated `StreamingOutputCall` clients. Each cell has a fresh
single-thread Tokio runtime and one plaintext loopback TCP connection.
It runs eight warmups and 16 sequential measured RPCs with identity encoding.
The server checks each 1,024-byte request. The client checks all four
1,024-byte replies against the seed-7 noise fixture and requires a clean end.
The server connection must finish within the test bound before runtime
shutdown. A task count of zero after shutdown includes tasks Tokio retired.

The test wraps only the three futures above. Each wrapper reuses a forwarding
waker while the parent stays the same. It counts `wake` and `wake_by_ref`
until the future returns `Ready`. Late callbacks still reach the parent.
A unit test changes the parent and checks both wake forms and a late callback.
Separate wrappers change waker identity across phases. Their own allocations,
the enabled copy counters and the shared runtime can affect scheduling.

The three test processes produced byte-identical JSON. The archive stores one
copy with SHA-256 `02cf8d02665b25c34e6ca6c7872efd59e03e0404d77a89440334598795700a29`.
The host ran Linux 6.18.64 x86-64, Rust 1.100.0, protoc 35.1 and the locked
Tokio 1.53.1, Prost 0.14.4 and Tonic 0.14.6. The local test profile used
`CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_INCREMENTAL=0`.

Next, distinguish a wait for queued replies from the
[deliberate producer yield](../../../pbrs-grpc/src/server/drain.rs#L1138)
and a wait on HTTP/2. Keep both queue depths and the paced control.
A change to batching needs a long-stream check and independent client
and server CPU, allocation and latency measurements under matched load.
[RX-10 remains open](../../gap-audit.md#start-the-next-task).
