# Comparing pbrs-grpc and Tonic with Prost on both endpoints

**December 14, 2026 · [`240cf1a`](https://github.com/mingley/pure-protobuf/commit/240cf1a2f92ee13e307026f3062cf1b0da598f28) · local dev-loop measurements**

Switching just the client gave a **1.25×** median unary throughput ratio
against a fixed Tonic 0.14.6 server on plaintext. Switching just the
server with a fixed native client gave **1.51×** on unary and **0.91×**
on four replies. Over TLS the native server's four-reply p99 exceeded
Tonic's in every block with that client. That is the most consistent
latency loss in this comparison.

[Plaintext](#plaintext) · [TLS](#tls) · [Scheduled load](#scheduled-load) · [Reproduce](#reproduce-the-comparison)

## Reading the tables

All **1,048,576 timed RPCs** completed at fixed concurrency, half with TLS.
Each RPC sent one 1 KiB request and returned one 1 KiB response or a
server stream of four 1 KiB responses. There were no rejections, failures,
missing latency samples or cgroup throttles during timing. The final three
columns report **client / server** costs per RPC. Latency covers the
entire RPC, through final status.

The [earlier matrix](../grpc-matched-endpoints-20261203/README.md) used a different
revision. Compare peers within a run, since host conditions also change.

The first table for each mode shows medians across four blocks. The second
swaps one endpoint at a time. Each ratio is **pbrs-grpc divided by Tonic**
within a block, then the median and observed range across blocks. Dividing
table medians can give a different result. Above 1 favors pbrs-grpc for
throughput. Below 1 favors pbrs-grpc for p99 and CPU.

The ranges describe variation across four blocks on one host. These short
runs provide no confidence intervals or independent-host evidence. At fixed
concurrency the request rate depends on response time. Use these results to
choose what to profile. Both the 3× throughput goal at a shared tail budget
and the one-third latency goal at a matched rate remain open.

The allocation counters ran separately for 98,304 RPCs. With a native
client, the native server requested 7.7 allocations per plaintext unary
versus 37.2 for Tonic. It also requested fewer allocations on four-reply
TLS streams (23.2 versus 49.7), yet the completion tail was longer.
[Timing the first reply](#does-the-tls-delay-appear-before-the-first-reply)
showed that the p99 ordering can change under different test conditions.

## Plaintext

[Timing](plaintext/timing.json) · [Allocation totals](plaintext/allocations.json)

| RPC | Client → server | Successful RPC/s | p50 µs | p99 µs | CPU µs/RPC | Allocations/RPC | Bytes/RPC |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | pbrs-grpc → pbrs-grpc | 57,691 | 133.1 | 320.0 | 24.7 / 7.9 | 10.0 / 7.7 | 10,706 / 13,430 |
| Unary | pbrs-grpc → Tonic | 44,151 | 169.5 | 433.0 | 24.4 / 25.6 | 12.3 / 37.2 | 10,839 / 25,886 |
| Unary | Tonic → pbrs-grpc | 37,937 | 181.0 | 506.0 | 36.9 / 11.0 | 37.0 / 14.5 | 26,805 / 14,500 |
| Unary | Tonic → Tonic | 34,222 | 209.9 | 508.1 | 36.0 / 37.8 | 37.0 / 37.2 | 26,749 / 25,977 |
| Four replies | pbrs-grpc → pbrs-grpc | 40,674 | 173.6 | 580.2 | 32.7 / 25.3 | 14.1 / 16.9 | 11,613 / 24,915 |
| Four replies | pbrs-grpc → Tonic | 40,792 | 175.8 | 486.1 | 27.5 / 30.8 | 19.0 / 45.2 | 13,723 / 31,851 |
| Four replies | Tonic → pbrs-grpc | 30,512 | 240.0 | 691.6 | 47.3 / 27.2 | 41.9 / 23.9 | 34,605 / 25,488 |
| Four replies | Tonic → Tonic | 32,536 | 229.7 | 576.2 | 40.9 / 37.8 | 42.0 / 45.2 | 34,640 / 31,792 |

| RPC | Changed endpoint | Fixed peer | Throughput | p99 | CPU of changed endpoint |
| --- | --- | --- | ---: | ---: | ---: |
| Unary | Client | pbrs-grpc | 1.52× (1.04–2.41) | 0.64× (0.49–0.95) | 0.68× (0.36–0.94) |
| Unary | Client | Tonic | 1.25× (1.00–1.46) | 0.81× (0.66–1.23) | 0.61× (0.45–0.93) |
| Unary | Server | pbrs-grpc | 1.51× (0.97–1.59) | 0.74× (0.51–0.96) | 0.31× (0.25–0.37) |
| Unary | Server | Tonic | 1.12× (0.86–1.36) | 0.93× (0.67–1.29) | 0.29× (0.25–0.50) |
| Four replies | Client | pbrs-grpc | 1.24× (0.94–1.39) | 0.99× (0.66–2.27) | 0.74× (0.66–0.83) |
| Four replies | Client | Tonic | 1.36× (1.05–1.74) | 0.92× (0.57–1.18) | 0.67× (0.59–0.73) |
| Four replies | Server | pbrs-grpc | 0.91× (0.71–1.03) | 1.36× (0.91–3.33) | 0.97× (0.72–1.06) |
| Four replies | Server | Tonic | 1.02× (0.80–1.26) | 1.10× (0.99–1.66) | 0.78× (0.61–0.90) |

## TLS

[Timing](tls/timing.json) · [Allocation totals](tls/allocations.json)

| RPC | Client → server | Successful RPC/s | p50 µs | p99 µs | CPU µs/RPC | Allocations/RPC | Bytes/RPC |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | pbrs-grpc → pbrs-grpc | 45,723 | 159.0 | 344.9 | 29.3 / 10.7 | 13.9 / 11.2 | 14,539 / 16,708 |
| Unary | pbrs-grpc → Tonic | 38,185 | 197.2 | 488.5 | 28.7 / 29.0 | 14.6 / 41.5 | 14,415 / 29,825 |
| Unary | Tonic → pbrs-grpc | 35,906 | 213.0 | 451.2 | 43.0 / 12.5 | 40.2 / 17.3 | 30,954 / 16,888 |
| Unary | Tonic → Tonic | 31,685 | 239.4 | 519.3 | 44.6 / 33.3 | 41.3 / 42.5 | 29,635 / 28,955 |
| Four replies | pbrs-grpc → pbrs-grpc | 29,676 | 231.5 | 908.6 | 37.8 / 39.1 | 21.0 / 23.2 | 25,042 / 30,797 |
| Four replies | pbrs-grpc → Tonic | 32,888 | 212.9 | 546.5 | 35.4 / 32.0 | 22.9 / 49.7 | 23,276 / 38,651 |
| Four replies | Tonic → pbrs-grpc | 25,595 | 286.2 | 809.5 | 52.8 / 38.5 | 47.4 / 28.2 | 43,854 / 31,275 |
| Four replies | Tonic → Tonic | 25,339 | 281.7 | 716.8 | 52.5 / 44.9 | 47.0 / 50.7 | 43,619 / 38,493 |

| RPC | Changed endpoint | Fixed peer | Throughput | p99 | CPU of changed endpoint |
| --- | --- | --- | ---: | ---: | ---: |
| Unary | Client | pbrs-grpc | 1.28× (0.98–2.26) | 0.79× (0.50–1.09) | 0.68× (0.40–1.11) |
| Unary | Client | Tonic | 1.18× (1.01–1.51) | 0.93× (0.77–1.03) | 0.65× (0.51–1.06) |
| Unary | Server | pbrs-grpc | 1.28× (1.08–1.62) | 0.74× (0.49–0.89) | 0.40× (0.31–0.45) |
| Unary | Server | Tonic | 1.14× (1.08–1.18) | 0.84× (0.70–0.98) | 0.37× (0.28–0.51) |
| Four replies | Client | pbrs-grpc | 1.27× (0.99–1.54) | 1.11× (0.75–1.57) | 0.69× (0.59–0.90) |
| Four replies | Client | Tonic | 1.30× (1.17–1.57) | 0.80× (0.60–0.94) | 0.69× (0.54–0.82) |
| Four replies | Server | pbrs-grpc | 0.96× (0.85–1.07) | 1.50× (1.37–2.08) | 1.08× (0.85–1.32) |
| Four replies | Server | Tonic | 1.04× (0.87–1.14) | 1.25× (0.79–1.28) | 0.90× (0.71–1.03) |

## What each run measures

Both transports call `grpc.testing.TestService` from the
[release benchmark](../../../rpc-bench/src/main.rs) with the same generated
Prost 0.14.4 messages. Each pair ran in fresh processes on one Linux host
(AMD EPYC 9V74, kernel 6.18.64). Both had two Tokio workers. Each used
one TCP loopback connection, identity compression, 16 MiB connection
and stream windows, 1 MiB frames and a response queue of eight messages.

- **Fixed concurrency.** The client kept up to eight calls active.
  Requests and each reply carried a 1 KiB zero-filled body. The client
  checked status, encoding, reply count and lengths. The separate
  scheduled test checks full contents. Both processes shared CPUs 0–3.
- **Timing.** Each cell completed 16,384 calls after dialing, with no
  application warmup. The [run order](../grpc-matched-endpoints-20261203/run.py)
  gives every endpoint pairing each position once in four blocks. The
  starting shape and which security mode ran first also alternated.
  Latency ends at final status. A stream counts as one completed RPC.
- **CPU.** User plus system CPU has 10 ms resolution per process.
  Client totals include startup, connection setup and reporting.
  The server interval covers the client lifetime. These coarse estimates
  include more work than the latency timer.
- **Allocations.** A separate counting build repeated the cells at
  1,024 and 2,048 calls. Subtracting process totals and dividing by
  1,024 estimates the incremental cost per call. The table shows the
  median of two blocks with reversed count order. Counts include
  reallocations. Requested bytes include count-dependent reporting.
- **TLS.** Both stacks used a test CA, `localhost` verification and a
  provider restricted to AES-128-GCM. The saved native handshake records
  report TLS 1.3 with `TLS13_AES_128_GCM_SHA256` and `h2`. Tonic-only
  connections have no independent handshake observation. Neither these
  local tests nor the plaintext runs establish physical-network capacity.

## Does the TLS delay appear before the first reply?

**The first-reply and completion p99 favored the same server in each
of eight pairs. Each server won four pairs.** Unlike the zero-filled
matrix above, this comparison found no consistent winner. With the
endpoints on separate cores the server tested first had lower p99 in
every pair. On shared cores the second server had lower p99 in every pair.

The native client, TLS, four replies, one connection and eight active
calls stayed fixed. Each cell now used 32 warmup calls, checked the full
seed-7 payloads and recorded time to the first decoded reply. The driver
only retains the first timestamp for a valid reply. The two placements
ran consecutively. Each used two Tokio workers per endpoint and reversed
server order every block. All 262,144 measured calls completed.

Each pair below shows **native / Tonic** latency in µs. Compare columns
within a row. Percentiles can describe different calls, so subtracting
these two p99s would not measure the remaining time after a first reply.

| CPUs | First server | First reply p99 | Completion p99 |
| --- | --- | ---: | ---: |
| Client on 1, server on 4 | Native | 697.9 / 706.6 | 710.8 / 720.3 |
| Client on 1, server on 4 | Tonic | 666.0 / 544.3 | 699.8 / 566.7 |
| Client on 1, server on 4 | Native | 484.7 / 544.9 | 502.2 / 557.7 |
| Client on 1, server on 4 | Tonic | 590.4 / 537.7 | 615.3 / 557.6 |
| Shared 0–3 | Native | 930.5 / 656.5 | 959.1 / 714.9 |
| Shared 0–3 | Tonic | 581.5 / 592.9 | 616.2 / 637.0 |
| Shared 0–3 | Native | 1,206.0 / 524.4 | 1,218.9 / 569.2 |
| Shared 0–3 | Tonic | 554.8 / 582.3 | 587.1 / 636.4 |

The separate-core runs used logical CPU 1 for the client and CPU 4 for the
server. The shared runs allowed both to use CPUs 0–3. The available CPU
budget also changed, and the two placements ran at different times.
The order pattern is a reason to interleave placements and collect more
blocks before attributing the difference to the transport. Keep the CPU
budget equal and change warmup and payload checks one at a time.

[Separate cores](first-reply.json.gz) · [Shared cores](first-shared.json.gz)

## Scheduled load

**All 32 fixed-rate runs without reply gaps exceeded the [scheduling limit](../../benchmark-contract.md#41-coordinated-omission-prevention).**
Median dispatch lag was 39–86% of median completion latency. The
limit is 10%. The generator was late even at 2,000 offers/s. At 8,000/s
both peers completed every call in both directions, yet lag still dominated.
These counts describe what the load driver delivered. They cannot establish
sustained capacity or a matched-rate latency advantage.

The [driver](../grpc-four-reply-offered-load-20261207/screen.py) varied
the client against a Tonic server, then the server against a native client.
It used plaintext, one connection, up to 32 calls in flight, CPU 1 for
the client and CPU 4 for the server. After 32 warmup calls it scheduled
4,096 offers per block at each constant rate. Both endpoints checked the
full seed-7 payload, including all four replies. The client measures
latency from scheduled arrival through completion. The driver still passes
`--timeout-secs=2`, which this load client ignores. Its timeout is five seconds.

Each cell shows **completed offers in block 1 / block 2** out of 4,096 in
each block. All remaining offers hit the local in-flight limit. There were
no RPC errors, timeouts, unfinished calls or missed schedule entries.

| Offered RPC/s | Native client | Tonic client | Native server | Tonic server |
| ---: | ---: | ---: | ---: | ---: |
| 2,000 | 4,039 / 4,047 | 4,045 / 4,042 | 4,005 / 4,048 | 4,044 / 4,050 |
| 8,000 | 4,096 / 4,096 | 4,096 / 4,096 | 4,096 / 4,096 | 4,096 / 4,096 |
| 16,000 | 4,038 / 4,096 | 4,065 / 4,078 | 4,096 / 4,096 | 4,094 / 4,062 |
| 32,000 | 2,323 / 2,358 | 2,391 / 1,544 | 2,615 / 2,221 | 2,366 / 1,832 |

Four separate controls at 200 offers/s passed the lag check. They inserted
three 10 ms reply gaps per call and used 128 offers after eight warmups.
That intentional delay alone exceeds the 5 ms completion budget.
The [December 11 client study](../grpc-client-four-reply-20261211/README.md)
also exceeded the lag limit on all 16 runs without reply gaps.

[Client reports](rate-client.json.gz) · [Server reports](rate-server.json.gz) · [How the lag check works](../../../bench/stack-matrix/scenarios/README.md#check-scheduling-lag-before-comparing-timings)

## Reproduce the comparison

From the repository root, Python 3.12 can verify the saved results without
building Rust or contacting a service.

```sh
study=docs/evidence/grpc-endpoints-20261214
python3 -B "$study/report.py"
python3 -B "$study/test_report.py"
python3 -B "$study/first_reply.py"
python3 -B "$study/first_reply.py" --shared
```

The replay checks the endpoint order, completed calls, latency sample
counts, observed native handshakes, paired sources and timing binaries.
It uses the [December 3 calculation](../grpc-matched-endpoints-20261203/summary.py)
for CPU, allocation slopes and all eight endpoint swaps per mode.
Negative controls change a handshake, a call count, a comparison peer
and other saved fields in memory.

### Run the clients and servers

Use a full Linux checkout with cgroup v2, Rust 1.100.0, `protoc` 35.1,
a C toolchain, Python 3.12 and logical CPUs 0–4 available to `taskset`.
Run from the repository root. This creates a detached worktree and keeps
the four-way measurements and the fixed-rate controls separate. The
pinned release profile uses thin LTO. For a smaller machine, limit Cargo
jobs and leave memory for the final compiler process. The report above
is the inexpensive way to inspect these results.

```bash
(
    set -euo pipefail
    study="$PWD/docs/evidence/grpc-endpoints-20261214"
    rev=240cf1a2f92ee13e307026f3062cf1b0da598f28
    work=$(mktemp -d)
    echo "Saving raw results in $work"
    git worktree add --detach "$work/source" "$rev"
    cd "$work/source"
    export CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$work/target"
    mkdir -p "$work/results"/{plaintext,tls}
    for mode in timing allocations; do
        build=()
        run=()
        if [[ "$mode" == timing ]]; then
            build+=(--no-allocation-counts)
        else
            run+=(--allocations)
        fi
        taskset -c 4 python3 -B scripts/build-rpc-bench.py --source "$rev" \
            --output "$work/$mode-build" "${build[@]}"
        taskset -c 0-3 python3 -B "$study/run.py" "$rev" \
            "$work/$mode-build" "$work/$mode" "${run[@]}"
        for profile in plaintext tls; do
            cp "$work/$mode/$profile/$mode.json" "$work/results/$profile/"
        done
        if [[ "$mode" == timing ]]; then
            bin="$work/timing-build/rpc-bench"
            for role in client server; do
                python3 -B docs/evidence/grpc-four-reply-offered-load-20261207/screen.py \
                    --client "$bin" --server "$bin" --mode timing --vary "$role" \
                    --out "$work/results/rate-$role.json.gz"
            done
        fi
    done
    python3 -B "$study/report.py" "$work/results"
    python3 -B "$study/first_reply.py" --build "$work/timing-build" \
        --reference "$work/results/tls/timing.json" --data "$work/results/first-reply.json.gz"
    python3 -B "$study/first_reply.py" --shared --build "$work/timing-build" \
        --reference "$work/results/tls/timing.json" --data "$work/results/first-shared.json.gz"
)
```

To refresh the [public numbers](../../../README.md#benchmarks), set `rev`
to the exact full commit, run both modes, and verify the lockfiles and
load settings still match. Retain the per-cell data, the losing workloads,
and the scheduling checks. Keep results at their measured commits.
