# Benchmarks

[Run locally](running.md) · [Open comparisons](../gap-audit.md) · [Previous studies](../benchmarks-history.md)

December 18, 2026 · AMD EPYC 9V74 · Linux x86-64 · Rust 1.100 · GCC 14.2 · glibc 2.41

These local measurements used a shared machine limited to four CPUs. **Before** is [`770d5d517`](https://github.com/mingley/pure-protobuf/commit/770d5d517f6d66dfc16f949641f1fa327c694e0a). Each row compares medians.
For CPU time, lower is better. Throughput counts completed calls per second.
The [qualification requirements](../benchmark-contract.md) call for dedicated
hosts on two architectures.

## Generated Rust

[`c7134a345`](https://github.com/mingley/pure-protobuf/commit/c7134a345fe436be5b1ca1f0e2f9b6fa2fe14e53) · [Samples](packed.csv) · [Commands](running.md#message-codecs)

CPU nanoseconds per message, including drop. Each message contains 256 packed
integers in 387 bytes. Both codecs parse the same slice. Parsing can defer work.
A full read visits every element. A round trip writes a new buffer without
accessing fields first.

| Field | Work | Before | pbrs | Prost 0.14.4 | Prost time ÷ pbrs time |
| --- | --- | ---: | ---: | ---: | ---: |
| `uint64` | Parse | 71 | 77 | 661 | 8.61× |
| `uint64` | Parse and read | 237 | 232 | 723 | 3.11× |
| `uint64` | Round trip | 677 | 156 | 1,641 | 10.51× |
| `sint32` | Parse | 68 | 79 | 650 | 8.23× |
| `sint32` | Parse and read | 228 | 235 | 671 | 2.86× |
| `sint32` | Round trip | 611 | 328 | 1,728 | 5.27× |
| `sint64` | Parse | 70 | 77 | 795 | 10.32× |
| `sint64` | Parse and read | 305 | 301 | 848 | 2.82× |
| `sint64` | Round trip | 718 | 155 | 1,927 | 12.44× |
| `int64` | Parse | 70 | 70 | 723 | 10.29× |
| `int64` | Parse and read | 223 | 229 | 758 | 3.31× |
| `int64` | Round trip | 150 | 148 | 1,738 | 11.71× |

For the three newly reusable types, a round trip fell from **13 allocation
requests to 3**. Prost used 8. The `int64` control already reused the bytes.
Overlong values, narrowing conversions and edits can require rewriting.
Parse-only time rose by 6–11 ns for the three new cases.

Ten blocks randomized all three builds on one CPU. Each process ran three
samples of 50,000 operations. Divide total CPU by iterations. A separate
instrumented run measured allocation and reallocation requests.

## Google wire kernel

[`adc77e87a`](https://github.com/mingley/pure-protobuf/commit/adc77e87ae8b822e8b52f83f101ad5fe51e61fa0) · [Samples](kernel.csv) · [Heap](kernel-heap.txt) · [Commands](running.md#google-wire-kernel)

CPU nanoseconds per operation for repeated eight-byte values. Both sides
verify the encoded bytes. Parse includes destruction. Clone starts with a
live source and drops each copy. Google's Rust bindings use the experimental
pbrs kernel. Clones have independent slots and can share immutable payloads.
C upb 35.1 uses `upb_Message_DeepClone`, which copies the payloads.

| Values | Work | Before | pbrs | C upb | C upb time ÷ pbrs time |
| --- | --- | ---: | ---: | ---: | ---: |
| 8 distinct | Parse | 232 | 238 | 126 | 0.53× |
| 8 distinct | Clone | 212 | 216 | 78 | 0.36× |
| 1,024 distinct | Parse | 22,114 | 22,766 | 9,812 | 0.43× |
| 1,024 distinct | Clone | 28,336 | 1,124 | 6,369 | 5.67× |
| 1,024 identical | Parse | 4,627 | 4,943 | 11,823 | 2.39× |
| 1,024 identical | Clone | 3,212 | 3,157 | 5,938 | 1.88× |
| 1,024 with every eighth empty | Parse | 20,351 | 20,280 | 9,504 | 0.47× |
| 1,024 with every eighth empty | Clone | 24,796 | 1,023 | 6,075 | 5.94× |

For 1,024 distinct values, cloning fell from **1,032 allocation requests to 6**.
The initial parse rose from 1,165 to 1,166 requests and added 32 live requested
bytes. Parsing remains slower than C upb here. Each array gains one pointer.
Shared data can outlive the original message, even after clearing a field.

The [samples](kernel.csv) include all 13 distributions, each run in six
orders on one CPU. The [heap data](kernel-heap.txt) counts only new allocations
during each operation. The C build uses `-O3 -DNDEBUG`.

## gRPC with the same codec

[`91b012c87`](https://github.com/mingley/pure-protobuf/commit/91b012c87b7bd2753be5500c5a8489869f1cff25) · [Commands](running.md#grpc)

Prost 0.14.4 on both sides. One plaintext loopback connection carries eight
concurrent calls with a 1 KiB request and 1 KiB per reply. Each endpoint
uses two Tokio workers. Calls run in a closed loop without compression.

### Throughput

The first three result columns hold the native client fixed and swap the server.
The last column switches both endpoints to Tonic 0.14.6.

| Replies | Before | pbrs-grpc | Tonic server | Tonic client and server |
| --- | ---: | ---: | ---: | ---: |
| 1 (unary) | 85,026 | 87,476 | 57,933 | 44,522 |
| 2 | 43,589 | 51,826 | 43,957 | 34,503 |
| 4 | 37,575 | 40,985 | 47,712 | 39,009 |
| 8 | 38,712 | 36,101 | 41,080 | 39,965 |
| 128 | 5,387 | 4,774 | 7,062 | 8,097 |

The [six timing blocks](rpc.csv) alternate endpoint order. All calls completed
successfully. A block runs 16,384 calls per combination, or 4,096 with
128 replies. Latency covers all replies and the final status. The offered
rate varies with completion speed, so use a separate fixed-rate test for
latency guarantees.

### Server costs with a fixed native client

The pairs below show **pbrs-grpc / Tonic**. Latency is the median of each
block's end-to-end percentiles. CPU is server time per completed call.

| Replies | p50 µs | p99 µs | CPU µs | Allocation requests | Requested bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 (unary) | 83 / 123 | 265 / 390 | 7.3 / 18.9 | 7.9 / 37.2 | 12,499 / 25,922 |
| 2 | 128 / 159 | 512 / 470 | 21.1 / 26.9 | 15.1 / 43.3 | 18,752 / 29,939 |
| 4 | 156 / 146 | 712 / 426 | 26.6 / 26.2 | 16.8 / 45.2 | 23,511 / 31,855 |
| 8 | 174 / 178 | 829 / 502 | 31.1 / 29.9 | 21.6 / 51.2 | 31,484 / 52,487 |
| 128 | 1,438 / 861 | 3,699 / 3,303 | 240.5 / 196.5 | 164.6 / 187.6 | 351,078 / 253,672 |

[Separate allocation runs](rpc-allocations.csv) use the baseline native client.
The candidate changes only `pbrs-grpc` to the version at `91b012c87`, keeping
the baseline core and adapter. The two blocks estimate per-call costs by subtracting totals at two call
counts. For two replies, native requested bytes fell from 21,926 to 18,752.
For eight they fell from 36,658 to 31,484. Unary requests rose from 7.6 to
7.9 per call. At 128 replies the native server requested more bytes than Tonic.

Batching estimates capacity from the first frame and the number of ready
messages. The first reservation for small contiguous frames stays under
40 KiB. A large first reply followed by small ones can leave unused capacity.
[Reading streaming results](running.md#read-streaming-results)

### CPU placement check

Throughput with the server on CPUs 1 and 2 and the client on 3 and 4.
The [same six blocks](rpc-pinned.csv) use the same binaries and payloads.

| Replies | Before | pbrs-grpc | Tonic server | Tonic client and server |
| --- | ---: | ---: | ---: | ---: |
| 1 (unary) | 72,176 | 76,289 | 44,156 | 33,959 |
| 2 | 40,691 | 42,029 | 40,260 | 30,539 |
| 4 | 36,025 | 30,249 | 39,548 | 31,052 |
| 8 | 29,858 | 26,305 | 33,638 | 28,740 |
| 128 | 4,884 | 5,245 | 5,964 | 6,529 |

Both runs favored the new server for unary and two replies. Four and
128 replies changed direction with CPU placement. Eight replies lost
throughput in both short runs.

The [longer eight-reply check](rpc-eight.csv) ran 98,304 calls per block.
Median throughput was 30,249 RPC/s before and 30,871 after. The median of
the six paired changes was −0.1%, so the longer run shows **no clear
throughput gain**. Median p99 rose from 1,030 to 1,084 µs. With the same
native client, the Tonic server delivered 36,001 RPC/s at 444 µs p99.

## Reflection

[Earlier JSON and reflection results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#reflection)
predate the descriptor borrowing changes.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)
