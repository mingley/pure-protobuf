# Reusing the deadline captured at admission

**With a five-second client timeout, server instructions per call fell
by 2.12–6.61% across six cases.** The [resource screen](both.jsonl)
passed. Throughput, elapsed CPU time, tail latency and the comparison
with Tonic remain unmeasured here. Public transport qualification applies
separately to the integrated source.

[Baseline 3e860a7](https://github.com/mingley/pure-protobuf/commit/3e860a7296937750d72f52c1d247d3cf78fe3ed6) · [Measured change](server.patch) · [Build hashes](pins.json) · [Samples](samples.json.gz)

## Median Callgrind instructions per complete RPC

| RPC | Client timeout | Single service | Change | Router | Change |
| --- | --- | ---: | ---: | ---: | ---: |
| Unary | 5 s | 29,036 → 27,564 | −5.07% | 29,993 → 28,009 | −6.61% |
| Four replies, 8 slots | 5 s | 46,674 → 45,013 | −3.56% | 47,388 → 45,629 | −3.71% |
| Four replies, 1 slot | 5 s | 65,881 → 64,487 | −2.12% | 66,820 → 64,927 | −2.83% |
| Unary | None | 22,748 → 22,100 | −2.85% | 23,467 → 22,550 | −3.91% |
| Four replies, 8 slots | None | 39,120 → 38,290 | −2.12% | 39,558 → 38,761 | −2.01% |
| Four replies, 1 slot | None | 57,302 → 56,633 | −1.17% | 57,789 → 57,054 | −1.27% |

Median requested heap bytes per call fell by 2.22–5.50%. Allocation counts
matched except for the single-service, eight-slot case with a timeout,
which rose from 21 to 21.002 per call. Boxed method futures stayed at
3,288 bytes for unary and 4,272 bytes for streaming.

## What changed and what we checked

The server takes the earlier of its own cap and the parsed peer timeout
once, measured from header acceptance. Dispatch reads that deadline
directly. It recomputes the deadline after an interceptor can edit metadata.
The router still checks the clock both after logging and after interception.

The [application control](verify.rs) exercised both builds through TCP
using a single service and a router. It checked metadata replacement
and removal, original peer timeout, server cap, extensions, tightening,
expiry and recovery. When the logging callback consumed the budget,
neither build constructed the late service future. The next RPC succeeded.

The main probe used a 256 KiB worker stack. [Smaller stacks](stacks.py)
gave the same outcome in both builds. The first 104 KiB baseline burst
overflowed its stack. The paired check reproduced that failure on both
dispatch paths at 104 and 108 KiB. All 48 launches at 112 and 128 KiB
passed. These limits depend on the build and fixture.

## Public transport checks

The [integrated runtime](https://github.com/mingley/pure-protobuf/commit/0ce95cae184b8b65801589d9bc5241bfdafbf59d)
includes the three measured server files and a [unit assertion](test.patch)
before the first getter. Its kernel includes the [dictionary change](../kernel-dictionary-clones/README.md).
The instruction numbers above apply to the server patch on 3e860a7.

Rust 1.100.0 passed all 966 unit tests with gRPC-Web enabled, including
18 focused deadline and cancellation tests, 110 deadline, gRPC-Web, binary
log and terminal accounting checks, three Tonic server tests and 101
transport tests. The first single-CPU serving run passed 1,098 of 1,099
tests. `unix_deadline_rsts_streams_before_and_after_headers` missed
its 80 ms deadline while waiting for headers. The same executable passed
12 isolated reruns on that CPU and all 1,099 tests with two CPUs allowed.
The deadline and assertions stayed unchanged. The cause remains open.

The [interop case lists](interop.json) match the
[earlier case outcomes](../sv-09e/interop.json) by peer, direction,
transport and status. Each profile ran once using test-profile binaries
and the scripts' `--skip-build` option. Counts include self checks where
the script runs them. The commands below build the normal binaries.

| Profile | Passed | Unsupported | Failed |
| --- | ---: | ---: | ---: |
| Native and grpc-go, plaintext | 46 | 8 | 0 |
| Native and grpc-go, TLS | 46 | 8 | 0 |
| Native mTLS | 18 | 0 | 0 |
| Tonic 0.14.6 | 54 | 18 | 0 |
| Local HTTP/2 client | 8 | 0 | 0 |
| Local HTTP/2 server | 2 | 0 | 0 |

The original upstream HTTP/2 driver, C++ and h2spec were outside this run.
The tests cover delayed handler construction. They do not establish
identical interceptor ordering between the single-service and router paths.

```bash
export RUST_TEST_THREADS=1
cargo test --locked -p pbrs-grpc --features grpc-web --lib -- \
    server::deadline:: sv09_timeout_tests sv09_cancel_tests
cargo test --locked -p pbrs-grpc --features grpc-web --test grpc_web \
    --test server_deadline --test server_deadline_extended --test deadline_admission \
    --test binlog --test server_terminal_accounting
cargo test --locked -p pbrs-grpc --features tonic --test tonic_server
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

## Reproduce

The [SV-09e driver](../sv-09e/README.md) used one fixed native Prost
client, a fresh plaintext connection and eight warmups per launch.
Both current-thread runtimes shared CPU 0. Every call verified timeout,
1 KiB bodies, reply count and terminal status. Across three repetitions,
reverse the order on the second. Subtract 32-call process totals from
128-call totals for instructions and 512-call totals for allocation
measurements. Divide by the difference in calls, then compare medians.
The [original gate](../sv-09e/gate.py) requires at least one 2% instruction
reduction with a timeout, no resource regression above 2% and no larger
method future.

From the repository root with Python 3.11+, replay the saved results.

```bash
d=docs/evidence/sv-09f
(cd "$d" && sha256sum -c SHA256SUMS)
python3 -B "$d/check.py"
```

To rebuild, use Linux x86-64, Rust 1.100.0, protoc 35.1, Valgrind 3.24,
cached Cargo dependencies and a permitted CPU. The release profile uses
opt-level 2, 16 codegen units and LTO off. The optional preparation check
extracts both sources and verifies the hashes without compiling. The
full run includes small-stack child processes that may exit on overflow.

```bash
out=$(mktemp -d)
CPU=0 bash "$d/replay.sh" "$out/prepare" --prepare
CPU=0 bash "$d/replay.sh" "$out/run"
```
