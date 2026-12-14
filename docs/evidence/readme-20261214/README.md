# Compare pbrs with Prost and Tonic

[All 28 message fixtures](#all-28-message-fixtures) · [Client and server results](#grpc-with-the-same-codec) · [Reproduce](#reproduce-the-comparison)

These are the two local comparisons in the [project README](../../../README.md#benchmarks)
for December 14, 2026. The [Prost survey](#protobuf-with-owned-output)
used [`754d694`](https://github.com/mingley/pure-protobuf/commit/754d694109c62f02c819677773a38f73bf65f70b)
on Linux with an AMD EPYC 9V74. The [Tonic comparison](../grpc-endpoints-20261214/README.md)
used `240cf1a` and kept Prost on both endpoints.
See the [benchmark contract](../../benchmark-contract.md) for qualification criteria.

## Protobuf with owned output

**Decoding and summing 256 packed IDs took 248 ns with pbrs and 767 ns
with Prost.** On a generated `Person`, decoding and reading all fields
took 325 ns and 256 ns respectively. If you build messages from scratch,
check construction separately. Prost won 23 of those 28 comparisons.

The [survey](../../../tonic-bench/src/main.rs) compares pbrs with Prost
0.14.4 in three fresh processes pinned to CPU 4. A win means a lower median
time in **all three**. The 3× column counts a subset of pbrs wins. Each
row covers 28 fixtures including a handwritten Person control. Four
additional mutation cases are outside this count.

| Operation | pbrs faster | Prost faster | Mixed | pbrs ≥3× | Fixtures at ≥3× |
| --- | ---: | ---: | ---: | ---: | --- |
| First encode after parsing | 18 | 8 | 2 | 3 | `packed_256`, `map_8`, `nest_d8` |
| Repeated encode | 16 | 8 | 4 | 1 | `packed_256` |
| Owned decode | 17 | 10 | 1 | 1 | `packed_256` |
| Decode and read all fields | 15 | 11 | 2 | 1 | `packed_256` |
| Build from scratch | 4 | 23 | 1 | 1 | `rpc_sparse` |
| **Total** | **70** | **60** | **10** | **7** | |

For `packed_256`, each encoder returns a new owned output. First encode
uses a different freshly parsed object per iteration and excludes parsing.
Repeated encode measures the same unchanged object, so caching can help.
pbrs can defer materializing packed values until access. The full read
decodes and sums every ID from 0 through 255. Construction uses `set_ids`
in pbrs and `collect` into a vector in Prost.

| 256 packed int64 IDs | pbrs ns | Prost ns | Prost time ÷ pbrs time |
| --- | ---: | ---: | ---: |
| First encode after parsing | 75.87 | 969.26 | 12.47–13.39× |
| Repeated encode | 24.10 | 985.32 | 36.61–44.98× |
| Owned decode | 62.14 | 735.36 | 11.14–12.38× |
| Decode and sum | 247.64 | 767.28 | 3.04–3.47× |
| Construction | 100.04 | 56.81 | 0.57× |

Times are medians of three process medians. Ratios show the minimum and
maximum within-process ratios, rounded to two decimals. The benchmark
checks encoded output and field reads, then times implementations in fixed
order. These are single-host observations. The codec timing build leaves
allocation counters off and measures elapsed time only.

[Build and host](build-and-runs.json) · Compressed JSON samples
[1](raw-1.json.gz) · [2](raw-2.json.gz) · [3](raw-3.json.gz)

### All 28 message fixtures

Each cell shows **pbrs / Prost** median time in nanoseconds. Lower is
better. The [report](#reproduce-the-comparison) also shows each range
of ratios across the three processes.

| Fixture | First encode | Repeated encode | Owned decode | Decode and read | Build |
| --- | ---: | ---: | ---: | ---: | ---: |
| `hello` | 23.0 / 10.6 | 23.4 / 6.87 | 36.7 / 29.4 | 38.3 / 26.7 | 6.91 / 6.50 |
| `hello_4kib` | 253 / 356 | 76.9 / 74.6 | 137 / 173 | 738 / 743 | 83.0 / 64.4 |
| `empty` | 2.44 / 0.55 | 1.90 / 0.66 | 0.30 / 0.27 | 0.27 / 0.27 | 0.54 / 0.27 |
| `id` | 19.8 / 9.00 | 19.1 / 6.50 | 4.82 / 5.96 | 3.52 / 5.96 | 0.81 / 0.27 |
| `scalars` | 26.7 / 32.8 | 25.6 / 32.1 | 20.1 / 31.6 | 16.6 / 32.4 | 1.22 / 0.68 |
| `name_short` | 20.4 / 10.7 | 19.6 / 6.81 | 38.2 / 30.2 | 40.1 / 27.1 | 15.6 / 6.50 |
| `name_80` | 21.1 / 11.6 | 19.6 / 11.6 | 49.0 / 35.1 | 55.0 / 43.6 | 20.7 / 18.7 |
| `name_4kib` | 209 / 321 | 75.0 / 72.6 | 143 / 171 | 702 / 730 | 86.8 / 84.1 |
| `blob_32` | 22.0 / 11.3 | 20.2 / 10.8 | 36.9 / 37.2 | 43.7 / 39.5 | 18.3 / 9.33 |
| `blob_4kib` | 205 / 248 | 78.4 / 80.8 | 106 / 187 | 684 / 751 | 91.7 / 79.7 |
| `blob_64kib` | 3,733 / 4,618 | 1,210 / 1,217 | 1,252 / 2,325 | 10,511 / 11,697 | 1,248 / 1,229 |
| `envelope` | 21.0 / 35.6 | 25.9 / 35.8 | 101 / 73.3 | 146 / 73.4 | 50.9 / 13.3 |
| `nest_d4` | 14.9 / 38.7 | 27.3 / 37.7 | 74.3 / 56.7 | 186 / 57.4 | 128 / 26.0 |
| `packed_16` | 37.3 / 62.7 | 20.7 / 64.1 | 40.4 / 120 | 67.3 / 117 | 62.8 / 8.16 |
| `packed_256` | 75.9 / 969 | 24.1 / 985 | 62.1 / 735 | 248 / 767 | 100 / 56.8 |
| `tags_4` | 29.0 / 29.5 | 24.1 / 27.6 | 97.0 / 123 | 112 / 124 | 78.8 / 52.9 |
| `tags_32` | 146 / 335 | 118 / 180 | 709 / 1,038 | 748 / 1,069 | 464 / 411 |
| `map_8` | 102 / 557 | 81.7 / 144 | 633 / 937 | 767 / 1,092 | 325 / 408 |
| `oneof_ok` | 20.6 / 11.4 | 20.3 / 6.58 | 38.0 / 36.1 | 35.0 / 32.3 | 13.1 / 6.77 |
| `rpc_mixed` | 119 / 203 | 94.5 / 187 | 564 / 791 | 780 / 847 | 343 / 328 |
| `rpc_sparse` | 21.5 / 23.7 | 23.6 / 23.8 | 12.5 / 28.7 | 10.3 / 29.5 | 1.08 / 11.9 |
| `nest_d8` | 15.2 / 101 | 52.5 / 100 | 88.0 / 140 | 383 / 142 | 267 / 61.9 |
| `oneof_err` | 20.7 / 11.2 | 20.2 / 6.82 | 38.0 / 37.1 | 36.1 / 32.2 | 9.25 / 7.04 |
| `rpc_sparse_path` | 24.1 / 24.0 | 22.0 / 24.4 | 42.7 / 46.6 | 41.8 / 49.8 | 17.0 / 15.8 |
| `headers_1` | 27.7 / 30.8 | 21.0 / 28.7 | 98.7 / 122 | 111 / 119 | 41.7 / 68.8 |
| `person_handwritten` | 41.9 / 72.6 | 39.0 / 71.2 | 131 / 239 | 146 / 260 | 82.8 / 112 |
| `person_generated` | 51.8 / 72.8 | 40.5 / 68.6 | 262 / 244 | 325 / 256 | 154 / 109 |
| `person_generated_extras` | 64.0 / 96.2 | 48.8 / 95.2 | 342 / 315 | 402 / 337 | 197 / 149 |

## gRPC with the same codec

Start with the [plaintext results](../grpc-endpoints-20261214/README.md#plaintext)
or [TLS results](../grpc-endpoints-20261214/README.md#tls). Each table
covers all four client and server pairings. Compare two rows that share
a client to isolate the server, or keep the server fixed to compare
clients. The CPU and allocation columns list the client first.

### What changes when you replace one endpoint?

On plaintext loopback with eight calls in flight and a Tonic server,
switching to the native client gave **1.25×** unary throughput. With
a native client, switching to the native server gave **1.51×** unary
throughput and **0.91×** four-reply throughput. These are medians of
paired ratios. The [scheduled runs](../grpc-endpoints-20261214/README.md#scheduled-load)
had too much generator lag to compare latency at matched load.

The [December 3 plaintext study](../grpc-matched-endpoints-20261203/README.md#endpoint-measurements)
at `bc4f20b` has its own replay. Run
`python3 -B docs/evidence/grpc-matched-endpoints-20261203/summary.py`.

## Reproduce the comparison

From the repository root, run the following with Python 3.12. It needs
no Rust build or network access.

```sh
python3 -B docs/evidence/readme-20261214/summary.py
```

The report verifies the three codec sample hashes and lists all 140
comparisons, then runs the [gRPC report](../grpc-endpoints-20261214/report.py)
for plaintext, TLS and scheduled load. To run just the first part, add
`--codec-only`. To check the combined output against both standalone
reports, run `python3 -B docs/evidence/readme-20261214/test_summary.py`.

Ratios above 1 favor pbrs for Prost time divided by pbrs time and for native
throughput divided by Tonic throughput. Lower p99 and CPU ratios are better.

### Rerun locally

To collect new protobuf samples, use a full checkout on Linux with Rust
1.100.0, `protoc` 35.1, a C compiler, Python 3.12, cgroup v2 and `taskset`.
Select an available CPU on your host. This creates a separate clean worktree
and stores results outside the source directory.

```bash
(
    set -euo pipefail
    study="$PWD/docs/evidence/readme-20261214"
    rev=754d694109c62f02c819677773a38f73bf65f70b
    work=$(mktemp -d)
    echo "Saving reports in $work"
    git worktree add --detach "$work/source" "$rev"
    cd "$work/source"
    export CARGO_BUILD_JOBS=1
    taskset -c 4 python3 -B "$study/codecs.py" "$rev" "$work/results"
    python3 -B "$study/summary.py" "$work/results" --codec-only
)
```

For gRPC, [rebuild both transport binaries and repeat the endpoint matrix](../grpc-endpoints-20261214/README.md#run-the-clients-and-servers)
at `240cf1a`.

When refreshing the [README](../../../README.md#benchmarks) and the
[benchmark index](../../benchmarks.md), update the revision, date and raw
samples for each comparison. Include full reads and construction alongside
encoding, and retain both endpoint directions and any losses.
