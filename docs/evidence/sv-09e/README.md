# Server deadline checks per RPC

**With a five-second client deadline, the patch reduced server instructions
by 3.52% for unary calls and 2.20% for four replies with eight queue slots**
using `Server::new`. Without a deadline the largest reduction was 0.60%.
These are Callgrind instruction counts. Throughput, CPU time, latency and
the gap to Tonic remain unmeasured here.

SV-09e · December 16, 2026 · [Baseline 61b9ac3](https://github.com/mingley/pure-protobuf/commit/61b9ac333a13dc20ee761594c3d9d0b238ead1ab) · [Measured patch](server.patch) · [All results](both.jsonl)

[Integrated server source at `24df802`](https://github.com/mingley/pure-protobuf/commit/24df802e0888fbc5141d7e7d8589283208988292) · [Interoperability results](interop.json)

The profile used the patch on `61b9ac3`. The integration tests also
included the [kernel changes](../kernel-array-owner/README.md). The
[server source hashes](candidate.sha256) agree across both builds.

## Median server instructions per complete call

| RPC | Client cap | Single service, before → after | Change | Router, before → after | Change |
| --- | --- | ---: | ---: | ---: | ---: |
| Unary | 5 s | 30,098 → 29,039 | −3.52% | 30,509 → 29,998 | −1.67% |
| Four replies, 8 slots | 5 s | 47,727 → 46,679 | −2.20% | 47,904 → 47,392 | −1.07% |
| Four replies, 1 slot | 5 s | 66,945 → 65,883 | −1.59% | 67,333 → 66,822 | −0.76% |
| Unary | None | 22,884 → 22,747 | −0.60% | 23,523 → 23,478 | −0.19% |
| Four replies, 8 slots | None | 39,264 → 39,119 | −0.37% | 39,610 → 39,558 | −0.13% |
| Four replies, 1 slot | None | 57,445 → 57,301 | −0.25% | 57,842 → 57,787 | −0.09% |

Median allocations and requested bytes matched in every case.
The method futures stayed at 3,288 bytes for unary and 4,272 bytes
for streaming. The [screen](gate.py) requires at least one 2% instruction
reduction with a deadline, no regression over 2% in any resource measure
and no larger future.

## What changed

The handler uses one effective timeout to derive both its duration and
its absolute deadline from header acceptance. An earlier or equal cap
needs only one read under the state lock. Tightening still takes the
minimum under lock and wakes the owner. Single-service dispatch skips a
duplicate read when there is no interceptor. It keeps the clock check
after binary logging, and still snapshots and rechecks the cap around
an interceptor. Router dispatch keeps both clock checks.

The [probe](probe.rs) checked timeout propagation,
reply contents, count and terminal status. All 24 [smoke cases](check.jsonl)
passed. It used no interceptors, binary logger or forced expiry.

## Compatibility checks

With Rust 1.100.0, all 18 focused unit tests, 57 live deadline and
gRPC-Web tests, 101 transport tests and 1,099 serving tests passed.
The new wake test checks that equal and later caps leave the owner asleep,
while a tighter cap wakes it once.

The [case lists](interop.json) include each direction. With the pinned
grpc-go (`dd51b1c90aaf`) and native binaries, 46 cases passed and eight
were unsupported in each of the cleartext and TLS profiles. All 18 native
mutual TLS cases passed. With the Tonic 0.14.6 interoperability peer,
54 passed and 18 were unsupported. The local HTTP/2 adapters passed
eight client and two server checks. No case failed or needed a retry.
The upstream HTTP/2 driver, C++ peer and h2spec remain unverified here.

From the repository root, run the following. The test run used debug
binaries with the interop scripts’ `--skip-build` option. These commands
use the scripts’ default builds.

```bash
cargo test --locked -p pbrs-grpc --features grpc-web --lib -- \
    server::deadline:: sv09_timeout_tests sv09_cancel_tests
cargo test --locked -p pbrs-grpc --features grpc-web --test grpc_web \
    --test server_deadline --test server_deadline_extended --test deadline_admission
cargo test --locked -p pbrs-grpc --test rpc --test gaps --test hostile \
    --test message_size --test timeout_limits --test pre_shape_reset \
    --test lifecycle --test regress_timeout --test retry_deadline_boundary --test serving
./scripts/grpc-interop.sh
./scripts/grpc-interop.sh --use-tls
./scripts/grpc-interop.sh --use-mtls --self-only
./scripts/grpc-interop-tonic.sh
./scripts/grpc-http2-interop.sh
./scripts/grpc-http2-server-interop.sh --skip-upstream
```

## How to reproduce

Each fresh loopback pair ran eight warmups and N sequential calls on
one plaintext HTTP/2 connection. One fixed native client used the Prost
codec and a 1,024-byte body inside two protobuf messages. A spawned
producer sent four replies. Both current-thread runtimes used CPU 2.
The server samples include startup, warmups and shutdown. Subtract
32-call totals from 128-call totals and divide by 96. For the separate
allocator build use 512 and 32 calls. Compare medians of three slopes
per build, reversing order on the middle repeat.

[Single service](summary.jsonl) · [Instructions, first pair](cg1.jsonl) · [Next two](cg2.jsonl) · [Allocation counts](count.jsonl) · [Router instructions](r-cg.jsonl) · [Router allocations](r-count.jsonl) · [Binary hashes](binaries.sha256)

From the repository root, verify the recorded data with Bash, GNU
coreutils and Python 3.11+. The optional preparation step extracts the
pinned source and checks both source hashes without compiling.

```bash
export root="$PWD"
script=docs/evidence/sv-09e/replay.sh
bash "$script" check
work=$(mktemp -d)
bash "$script" prepare "$work/sources"
```

For a full offline run use Linux x86-64, Rust 1.100.0, protoc 35.1,
cached locked dependencies, GNU patch, taskset and Valgrind 3.24.
Choose a permitted CPU. The [build](build.sh) enables Prost and uses
release opt-level 2, 16 codegen units and LTO off. Output paths must
be fresh. CL-09k shares the baseline build and [bidi helper](live.rs)
and applies its own client change separately.

```bash
CPU=2 bash "$script" run "$work/replay"
```
