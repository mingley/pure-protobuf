# gRPC client and server vs Tonic 0.14.6

**December 16, 2026** · [`a1ee165`](https://github.com/mingley/pure-protobuf/commit/a1ee1658e206f6ec5997f416bcd3e9e9a7368f5e) · [Reproduce](#reproduce) · [All benchmarks](../../benchmarks/README.md)

With **Prost 0.14.4 on both endpoints**, replacing both Tonic endpoints
with pbrs-grpc yielded 1.74× the unary RPC/s on plaintext and 1.95× on TLS
by median paired ratio. With four replies the ratios were 0.91× and
0.99×. No endpoint alone reached 2× throughput in any of its 32 pairs.

**The clearest loss is server streaming.** With the client held at pbrs,
Tonic served four replies faster on plaintext in all four blocks. Tonic
also had lower p99 in all eight plaintext and TLS blocks with this client.
On plaintext the pbrs server requested fewer allocations (17.2 vs 45.2
per call) yet used more CPU (28.1 vs 24.4 µs). Start there when profiling
response delivery. The two-server comparison keeps the client constant.

### Reading the tables

- The first table for each mode gives medians over four blocks.
  CPU, allocation requests and requested bytes show **client / server**
  per completed RPC. Latency covers the whole call through final status.
- The second table switches one endpoint while keeping the other fixed.
  **Above 1 favors pbrs**. Ratios use pbrs / Tonic for throughput and
  Tonic / pbrs for latency and CPU at the changed endpoint. Calculate
  the ratio within each block before taking the median. The range shows
  the smallest and largest throughput ratios across blocks.
- All 1,048,576 timed RPCs and 98,304 separate allocation-counted RPCs
  completed. No cgroup throttle events occurred. These fixed-concurrency
  measurements share one machine. They do not qualify capacity at a fixed
  p99, latency at equal offered load or an improvement over an earlier build.

## Plaintext

[Timing](plaintext/timing.json) · [Allocation totals](plaintext/allocations.json)

| RPC | Client → server | RPC/s | p50 µs | p99 µs | CPU µs | Allocations | Bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | pbrs → pbrs | 82,023 | 87 | 259 | 15.9 / 7.6 | 10.7 / 7.7 | 10,685 / 13,463 |
| Unary | pbrs → Tonic | 58,188 | 121 | 360 | 18.3 / 19.5 | 12.0 / 37.2 | 10,947 / 25,941 |
| Unary | Tonic → pbrs | 56,847 | 121 | 379 | 25.6 / 9.5 | 37.1 / 14.7 | 26,944 / 13,945 |
| Unary | Tonic → Tonic | 47,400 | 144 | 456 | 28.1 / 24.7 | 36.8 / 37.2 | 26,600 / 25,937 |
| Four replies | pbrs → pbrs | 39,075 | 159 | 828 | 29.3 / 28.1 | 15.5 / 17.2 | 12,011 / 24,833 |
| Four replies | pbrs → Tonic | 48,645 | 140 | 449 | 24.1 / 24.4 | 19.3 / 45.2 | 15,273 / 31,812 |
| Four replies | Tonic → pbrs | 37,158 | 173 | 698 | 33.9 / 28.4 | 41.8 / 23.5 | 33,289 / 25,381 |
| Four replies | Tonic → Tonic | 43,048 | 166 | 470 | 30.8 / 28.4 | 42.1 / 45.2 | 34,754 / 31,816 |

| RPC | Change | Fixed peer | RPC/s ratio [range] | p50 ratio | p99 ratio | CPU ratio |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Unary | client | pbrs | 1.47 [1.43–1.64] | 1.39 | 1.44 | 1.56 |
| Unary | client | Tonic | 1.20 [0.90–1.66] | 1.14 | 1.26 | 1.45 |
| Unary | server | pbrs | 1.36 [1.26–1.94] | 1.34 | 1.32 | 2.57 |
| Unary | server | Tonic | 1.11 [1.05–1.47] | 1.19 | 0.91 | 2.59 |
| Four replies | client | pbrs | 1.05 [1.00–1.33] | 1.06 | 0.85 | 1.12 |
| Four replies | client | Tonic | 1.13 [1.09–1.23] | 1.18 | 1.04 | 1.29 |
| Four replies | server | pbrs | 0.80 [0.78–0.83] | 0.91 | 0.54 | 0.86 |
| Four replies | server | Tonic | 0.88 [0.68–0.93] | 0.97 | 0.62 | 0.98 |

## TLS

[Timing](tls/timing.json) · [Allocation totals](tls/allocations.json)

| RPC | Client → server | RPC/s | p50 µs | p99 µs | CPU µs | Allocations | Bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | pbrs → pbrs | 61,512 | 107 | 389 | 21.4 / 10.4 | 13.5 / 11.4 | 14,146 / 16,883 |
| Unary | pbrs → Tonic | 50,569 | 141 | 428 | 22.9 / 23.8 | 14.3 / 41.5 | 13,581 / 29,848 |
| Unary | Tonic → pbrs | 50,725 | 141 | 385 | 28.7 / 10.7 | 40.4 / 17.3 | 31,128 / 17,768 |
| Unary | Tonic → Tonic | 32,849 | 201 | 721 | 35.4 / 31.1 | 41.5 / 42.6 | 30,523 / 29,533 |
| Four replies | pbrs → pbrs | 30,681 | 201 | 932 | 35.4 / 33.0 | 19.0 / 23.1 | 28,247 / 30,151 |
| Four replies | pbrs → Tonic | 40,507 | 170 | 505 | 28.4 / 27.5 | 22.2 / 49.7 | 24,721 / 38,544 |
| Four replies | Tonic → pbrs | 31,601 | 211 | 786 | 41.8 / 33.0 | 47.4 / 28.7 | 43,765 / 32,005 |
| Four replies | Tonic → Tonic | 32,694 | 216 | 741 | 39.1 / 34.2 | 46.6 / 50.3 | 43,738 / 37,858 |

| RPC | Change | Fixed peer | RPC/s ratio [range] | p50 ratio | p99 ratio | CPU ratio |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Unary | client | pbrs | 1.22 [0.92–1.61] | 1.37 | 1.06 | 1.32 |
| Unary | client | Tonic | 1.39 [1.27–1.82] | 1.36 | 1.52 | 1.57 |
| Unary | server | pbrs | 1.28 [1.01–1.58] | 1.40 | 1.04 | 2.38 |
| Unary | server | Tonic | 1.49 [1.31–1.84] | 1.41 | 1.58 | 3.14 |
| Four replies | client | pbrs | 1.02 [0.68–1.51] | 1.14 | 0.76 | 1.20 |
| Four replies | client | Tonic | 1.39 [1.05–1.65] | 1.42 | 1.28 | 1.48 |
| Four replies | server | pbrs | 0.81 [0.52–1.16] | 0.90 | 0.58 | 0.89 |
| Four replies | server | Tonic | 1.05 [0.95–1.14] | 1.01 | 1.03 | 1.08 |

## Where does the four-reply gap appear?

**SB-27r.** With the same pbrs client, the pbrs server's first decoded
reply already arrived later at p99 in **15 of 16** paired plaintext blocks.
Tonic also finished earlier at p99 in all 16 blocks with the observer off.
Start by profiling the path to the first reply, including scheduling.
These measurements cannot assign the delay to a server function.

Each cell below shows **pbrs / Tonic** server times in µs, medians of four
blocks. The final column averages the interval from the first response
to stream completion in each block, then takes the median. For each block
we subtract the two means over the same completed calls. Only the final
three columns use the extra clock and sample recorder.

| Placement or input | Completion p99, observer off | First p99 | Completion p99 | Mean after first |
| --- | ---: | ---: | ---: | ---: |
| Shared CPUs | 820 / 342 | 571 / 340 | 605 / 360 | 8.2 / 11.0 |
| Split CPUs | 680 / 370 | 648 / 309 | 675 / 330 | 8.4 / 13.6 |
| Shared, 32 warmups | 609 / 353 | 669 / 368 | 707 / 401 | 8.6 / 14.8 |
| Shared, noise and full validation | 630 / 359 | 583 / 285 | 628 / 312 | 8.9 / 11.5 |

The [64 new cells](delivery.json.gz) used the same timing binary and
1,048,576 successful timed calls. The [driver](delivery.py) balances
both servers and the observer's on/off positions. Split runs swap CPU
pairs 0–1 and 2–3 between client and server. Warmups run sequentially.
The last row changes both the payload and its validation. First delivery
ends at the first decoded reply before the body check. Completion includes
all four replies and final status. The observer can shift completion times,
and one shared block reversed the first-reply ordering. This closed-loop
diagnostic leaves the main tables unchanged. We discarded an earlier run
that overlapped another benchmark. The repeat saw no cgroup throttling.

To investigate that gap, compare [time to headers](../rx-10f/README.md)
and [task polls by endpoint](../rx-10g/README.md). These separate runs use
the same timing binary. Neither changes the endpoint comparison.

## Workload and limits

Each cell starts new [client and server processes](../../../rpc-bench/src/main.rs)
on Linux 6.18.64, AMD EPYC 9V74. They share logical CPUs 0–3, with two Tokio
workers per process, a single loopback connection, up to eight calls in
flight, identity compression and a response queue of eight. A call sends
one 1 KiB request and receives one or four 1 KiB replies. The client checks
status, encoding, reply count and lengths. This benchmark does not exercise
client streaming, bidirectional uploads or service discovery.

Each timing block measures 16,384 completed calls per cell after dialing,
without warming up the application. The [schedule](../grpc-matched-endpoints-20261203/run.py)
balances each pairing across all four positions. The starting shape and
TLS order alternate. The client CPU interval includes startup and reporting.
The server CPU interval covers the client lifetime. CPU resolution is 10 ms
per process. The counting binary measures two blocks of 1,024 and 2,048
calls with reversed count order. The estimated requests and bytes per call
use the difference in totals divided by 1,024. They include reallocations
and count-dependent reporting.

TLS uses the test CA and verifies `localhost`. The saved native handshake
records show TLS 1.3, AES-128-GCM and ALPN `h2`. Tonic has no independent
handshake observer. The [earlier scheduled tests](../grpc-endpoints-20261214/README.md#scheduled-load)
exceeded the scheduling lag limit. Keep those results separate.

## Reproduce

Run `python3 -B docs/evidence/grpc-endpoints-20261216/report.py` at the
repository root to verify the retained samples and print both tables.
Use `python3 -B docs/evidence/grpc-endpoints-20261216/delivery.py` to see
first-response and completion times for each profile and paired deltas.
For a fresh comparison, use Rust 1.100.0 and Python 3.12 on a quiet Linux
host with four available cores and `protoc` 35.1. Keep the results outside
the checkout. The harness validates the source, lockfiles, binaries,
successful calls, latency population and native TLS observations.

```sh
set -eu
rev=a1ee1658e206f6ec5997f416bcd3e9e9a7368f5e
out=$(mktemp -d)
git worktree add --detach "$out/src" "$rev"
(
    cd "$out/src"
    driver=docs/evidence/grpc-endpoints-20261214/run.py
    python3 -B scripts/build-rpc-bench.py --source "$rev" --output "$out/clock" --no-allocation-counts
    python3 -B scripts/build-rpc-bench.py --source "$rev" --output "$out/count"
    taskset -c 0-3 python3 -B "$driver" "$rev" "$out/clock" "$out/times"
    taskset -c 0-3 python3 -B "$driver" "$rev" "$out/count" "$out/counts" --allocations
    for mode in plaintext tls; do
        cp "$out/counts/$mode/allocations.json" "$out/times/$mode/"
    done
)
python3 -B docs/evidence/grpc-endpoints-20261216/report.py "$out/times"
python3 -B docs/evidence/grpc-endpoints-20261216/delivery.py \
    --source "$out/src" --build "$out/clock" --data "$out/delivery.json.gz"
git worktree remove "$out/src"
```
