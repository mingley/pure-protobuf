# Benchmarks

[Run locally](running.md) · [All samples](../evidence/recovered-comparison-20261219) · [Open work](../gap-audit.md) · [Previous results](../benchmarks-history.md)

December 19, 2026 · shared AMD EPYC 9V74 · Linux x86-64 · four CPUs of quota · Rust 1.100 · GCC 14.2

Times and rates are medians. Speedups are medians of ratios **within each
block**, so dividing the displayed columns can give a different answer.
Above 1× favors pbrs. Win counts use unrounded ratios, including close
results. See [qualification requirements](../benchmark-contract.md) for
dedicated hosts and additional architectures.

## Generated Rust

[Before](https://github.com/mingley/pure-protobuf/commit/b9cba930c76e5b804f35cc17a978ac4ef580233e) · [pbrs](https://github.com/mingley/pure-protobuf/commit/7e0375416b77fd087c695393e01f34b1d2864144) · Prost 0.14.4 · [Fixed inputs](../evidence/recovered-comparison-20261219/packed.csv) · [Shuffled inputs](../evidence/recovered-comparison-20261219/shuffled.csv)

CPU ns per 256-element message, including drop. A full read includes
parsing. A round trip parses and writes to a fresh buffer without reading
the fields first. Shuffled runs cycle through 128 orders of the same
values. The two input sets also differ in cache footprint.

| Input | Work | Before | pbrs | Prost | vs Prost |
| --- | --- | ---: | ---: | ---: | ---: |
| Fixed `uint32` | Full read | 751.7 | 763.0 | 892.7 | 1.21× |
| Fixed `uint32` | Round trip | 407.7 | 208.8 | 2,166 | 10.39× |
| Fixed `sint32` | Full read | 205.3 | 218.4 | 712.2 | 3.30× |
| Fixed `sint32` | Round trip | 246.0 | 141.4 | 1,741 | 12.32× |
| Fixed `uint64` | Parse | 64.9 | 68.4 | 803.7 | 11.98× |
| Fixed `uint64` | Full read | 225.6 | 223.7 | 831.3 | 3.73× |
| Fixed `uint64` | Round trip | 140.2 | 139.2 | 1,797 | 12.88× |
| Shuffled `uint32` | Parse | 85.2 | 85.2 | 1,974 | 23.78× |
| Shuffled `uint32` | Full read | 2,126 | 2,104 | 1,919 | 0.91× |
| Shuffled `uint32` | Round trip | 411.7 | 206.7 | 4,326 | 20.88× |
| Shuffled `sint32` | Parse | 64.1 | 63.7 | 1,140 | 18.12× |
| Shuffled `sint32` | Full read | 1,415 | 588.8 | 1,178 | 1.96× |
| Shuffled `sint32` | Round trip | 254.6 | 146.5 | 2,979 | 20.32× |
| Shuffled `uint64` | Parse | 66.7 | 69.7 | 1,169 | 17.20× |
| Shuffled `uint64` | Full read | 1,386 | 567.1 | 1,228 | 2.14× |
| Shuffled `uint64` | Round trip | 150.0 | 151.8 | 2,906 | 19.01× |

Checking 16 possible endings together shortened unedited `uint32` and
`sint32` round trips in every block of both suites. A continuation mask
lets the full reader handle a mix of one- and two-byte values without
dispatching on every integer. Shuffled `uint64` full reads fell from
1,386 to 567 ns. Shuffled `sint32` and `sint64` reads also improved in
all six blocks.

Against Prost, pbrs won all 11 shuffled parses and round trips but only
**five full reads**. Across 13 fixed inputs it won ten parses, ten round
trips and eight reads. Against the previous build, fixed `sint64` reads
slowed in all six blocks (285 to 308 ns). Shuffled 256-element wide
integers and 16-element `uint32` reads also regressed in every block.

## Google wire kernel

[Before](https://github.com/mingley/pure-protobuf/commit/b9cba930c76e5b804f35cc17a978ac4ef580233e) · [pbrs](https://github.com/mingley/pure-protobuf/commit/8839b7a0fcff8fdc6d595a5d965b15bb34425581) · [Peer versions](../evidence/recovered-comparison-20261219/kernel-versions.txt) · [14,000 samples](../evidence/recovered-comparison-20261219/kernel.csv.gz) · [Allocation requests](../evidence/recovered-comparison-20261219/kernel-alloc.csv)

CPU ns per operation, including drop. **Fast** is C upb v35.1 with
FASTTABLE. **C** uses the upb sources shipped in Google Rust 4.35.1.
**Google** uses the Rust bindings with upb. All builds validate the same
fixture. The experimental kernel can defer mutable storage and share
immutable data across clones. C upb deep-copies the payloads.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One value · first edit | 153.7 | 152.7 | 44.8 | 43.8 | 108.7 | 0.30× |
| Distinct · parse | 536.5 | 531.1 | 5,221 | 9,880 | 14,996 | 10.26× |
| Distinct · scan | 2,521 | 2,529 | 2,390 | 2,668 | 7,425 | 0.93× |
| Distinct · parse and scan | 3,075 | 3,047 | 7,590 | 12,356 | 22,971 | 2.42× |
| Distinct · clone | 19.8 | 19.2 | 7,763 | 6,037 | 16,381 | 405.31× |
| Distinct · first edit | 1,066 | 1,051 | 4,990 | 10,347 | 14,786 | 4.76× |
| Alternating · parse | 29,516 | 25,781 | 23,543 | 30,271 | 40,265 | 0.91× |
| Alternating · first edit | 30,296 | 26,595 | 23,444 | 29,410 | 40,134 | 0.88× |
| Alternating · encode | 9,419 | 555.4 | 9,899 | 9,568 | 11,875 | 17.32× |
| Mixed lengths · parse | 31,169 | 26,976 | 19,745 | 28,450 | 41,246 | 0.73× |
| Mixed lengths · encode | 10,648 | 7,727 | 10,246 | 10,064 | 12,528 | 1.31× |
| GoogleMessage2 · parse | 432.4 | 424.3 | 636.5 | 1,158 | 1,561 | 1.48× |
| GoogleMessage2 · mutable | 2,360 | 2,386 | 603.4 | 1,117 | 1,514 | 0.25× |
| GoogleMessage2 · forward | 463.8 | 465.7 | 1,688 | 2,181 | 2,775 | 3.65× |

Distinct uses 1,024 eight-byte strings. Alternating and mixed lengths
interleave 1,024 bytes values with 1,024 UTF-8 strings. Rebuilding a
fixed-width field once cut parse requests from 27 to 23 and requested
bytes from 66,552 to 54,152. Variable lengths still need individual
headers during encoding. Iterating over their validated ranges brought
encoding below the baseline after an [earlier regression](../evidence/recovered-comparison-20261219/kernel-fixed.csv.gz).
Scanning that same message rose from 5.92 to 6.14 µs. Requested bytes exclude retained
backing allocations and cannot measure peak live memory.

Against FASTTABLE across all 22 byte-array cases, pbrs won 18 parses,
22 clones, 22 encodes, 15 combined parses and scans, and **two scans of
existing messages**. It won 12 of 18 first edits. On ten mixed records,
pbrs won every parse and forward and lost every parse followed by mutable
access. Compared with the previous Rust kernel, pbrs won 11 of 22 byte-array
parses and three of ten mixed-record parses.
[Print all 280 comparisons](running.md#inspect-the-published-data).

## gRPC with the same codec

[Before](https://github.com/mingley/pure-protobuf/commit/8b9cd665556cab53712d79c20551779702a84075) · [Combined implementation](https://github.com/mingley/pure-protobuf/commit/8839b7a0fcff8fdc6d595a5d965b15bb34425581) · Tonic 0.14.6 · Prost 0.14.4 · [All nine endpoint pairs](../evidence/recovered-comparison-20261219/final-prost.csv)

Completed RPC/s over plaintext loopback. One connection, two workers per
endpoint, eight calls in flight and 1 KiB per message. Six blocks reverse
order and swap CPU placements after each pair. **vs Before** gives the paired change
in native throughput. **Pair** compares both
native endpoints with both Tonic endpoints. **Server** uses a fixed Tonic
client. **Client** uses a fixed Tonic server.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 85,389 | 84,558 | 46,150 | +0.9% | 1.85× | 1.10× | 1.11× |
| Server × 2 | 48,855 | 49,702 | 43,332 | +15.1% | 1.24× | 0.96× | 1.14× |
| Server × 4 | 48,123 | 55,993 | 42,799 | +10.9% | 1.32× | 1.09× | 1.22× |
| Server × 8 | 44,011 | 43,306 | 37,416 | +15.7% | 1.23× | 1.01× | 1.18× |
| Server × 128 | 9,077 | 10,073 | 7,467 | +8.7% | 1.26× | 1.41× | 1.02× |
| Client × 8 | 61,968 | 60,549 | 38,853 | −5.9% | 1.54× | 1.00× | 1.32× |
| Client × 128 | 10,661 | 12,150 | 10,327 | −5.9% | 1.15× | 1.01× | 0.74× |
| Ping-pong × 8 | 11,053 | 11,022 | 9,615 | −2.1% | 1.14× | 1.01× | 1.08× |
| Pipelined × 128 | 7,099 | 6,459 | 5,962 | −10.2% | 1.05× | 1.07× | 1.00× |

### Native codec with pbrs-grpc

[Samples](../evidence/recovered-comparison-20261219/final-pbrs.csv) · Same settings using generated pbrs messages on native endpoints and Prost on Tonic.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 87,865 | 88,004 | 44,693 | +0.0% | 1.96× | 1.10× | 1.28× |
| Server × 2 | 56,635 | 59,541 | 43,017 | +5.2% | 1.49× | 1.20× | 1.23× |
| Server × 4 | 53,457 | 53,747 | 43,559 | −0.9% | 1.26× | 0.94× | 1.14× |
| Server × 8 | 44,096 | 47,816 | 36,887 | +3.5% | 1.29× | 1.13× | 1.26× |
| Server × 128 | 10,643 | 11,080 | 6,867 | +9.2% | 1.72× | 1.52× | 1.10× |
| Client × 8 | 65,126 | 64,152 | 43,696 | −6.0% | 1.41× | 1.08× | 1.28× |
| Client × 128 | 13,117 | 11,968 | 10,318 | −4.4% | 1.17× | 0.98× | 0.96× |
| Ping-pong × 8 | 12,103 | 10,860 | 9,227 | −15.0% | 1.13× | 1.09× | 1.10× |
| Pipelined × 128 | 6,778 | 7,323 | 6,203 | +15.4% | 1.24× | 1.13× | 0.98× |

Both native pairs won all nine throughput comparisons with Tonic in
these runs. Endpoint results differ. With a Tonic client, the native
server produced two replies at 0.96× with Prost and four at 0.94× with
pbrs. Some ratios close to parity round to 1.00×.

Compared with the previous native pair, both codecs lost throughput
on 8 and 128 uploads and on ping-pong by paired median. The pbrs ping-pong change was
−15.0%. Pipelining went in opposite directions (−10.2% with Prost,
+15.4% with pbrs). These are local results on shared hardware.

With a fixed Tonic server, the native Prost client ran at 0.74× Tonic's
rate for 128-message uploads. The [longer check](../evidence/recovered-comparison-20261219/upload-long.csv)
ran 16,384 calls per client in each of 12 blocks. The native client
beat Tonic in ten blocks (1.04× paired median) and trailed the earlier
native client by 0.5%. The short-run deficit did not persist.

### HTTP/2 DATA fragmentation

**Rejected experiment.** Waiting for an entire write reduced reassembly
but cost throughput in the longer fixed-client controls. The shipping
path still sends a prefix when the whole write cannot fit.

[Isolated transport change](https://github.com/mingley/pure-protobuf/commit/51195f6bc9f89a65cef46977403b021110c4ce53) · [Original patch replay](../evidence/recovered-comparison-20261219/replay.csv) · [All controls](../evidence/recovered-comparison-20261219)

A fixed native client counted bytes appended to its reassembly buffer.
Each cell ran 36 calls without warmup. Counts can include part of the
five-byte gRPC envelope. They exclude allocator copies, codec work and
HTTP/2 buffering. Gzip counts compressed input.

| Replies × payload | Before | Whole writes | Tonic server |
| --- | ---: | ---: | ---: |
| [128 × 4 KiB](../evidence/recovered-comparison-20261219/copy-4k.csv) | 18,482 | 0 | 0 |
| [128 × 64 KiB](../evidence/recovered-comparison-20261219/copy-64k.csv) | 75,899,964 | 524,352 | 622,668 |
| [64 × 32 KiB](../evidence/recovered-comparison-20261219/copy-smaller.csv) | 7,228,210 | 0 | 0 |
| [64 × 128 KiB](../evidence/recovered-comparison-20261219/copy-128k.csv) | 135,077,940 | 1,441,880 | 1,048,640 |
| [64 × 256 KiB](../evidence/recovered-comparison-20261219/copy-bigger.csv) | 415,510,945 | 3,801,204 | 5,767,344 |
| [64 × 128 KiB · TLS](../evidence/recovered-comparison-20261219/copy-tls.csv) | 235,093,098 | 1,310,800 | 852,020 |
| [64 × 128 KiB · gzip](../evidence/recovered-comparison-20261219/copy-gzip.csv) | 0 | 0 | 0 |
| [64 × 128 KiB · verified data](../evidence/recovered-comparison-20261219/copy-noise.csv) | 154,019,028 | 1,769,580 | 917,560 |
| [64 × 128 KiB · verified data, native codec](../evidence/recovered-comparison-20261219/copy-native.csv) | 194,065,980 | 1,572,960 | 1,048,640 |

At 64 × 128 KiB, 301,989,888 payload bytes crossed the connection.
The six runs ranged from 119,676,040 to 176,826,980 copied bytes before
and 1,441,880 to 2,359,440 after. The experiment waits for a complete write
to fit the local queue. Larger frames, small peer windows and HTTP/2
frame limits can still force splits.

With a fixed native client the short plaintext, TLS, gzip and verified
payload comparisons won 3, 4, 3 and 2 of six blocks respectively.
[The 216-call repeat](../evidence/recovered-comparison-20261219/room-longer.csv)
lost throughput in seven of twelve blocks with each fixed client. The
[432-call repeat](../evidence/recovered-comparison-20261219/edge-fixed.csv)
tested [the reviewed variant](https://github.com/mingley/pure-protobuf/commit/5f9387505edf3d8d12f98a315c305192908540d1)
with all six server orders on both CPU placements. Changes below compare
each server to the baseline within a block. No run here qualifies p99.

| Fixed client | Server | RPC/s | Change | Blocks faster | Completion p50 |
| --- | --- | ---: | ---: | ---: | ---: |
| Native | Before | 326.4 | — | — | 11.73 ms |
| Native | Whole writes | 275.1 | −12.2% | 3/12 | 12.98 ms |
| Tonic | Before | 318.5 | — | — | 10.99 ms |
| Tonic | Whole writes | 275.9 | −14.7% | 0/12 | 12.86 ms |

The native client's paired CPU cost fell 18.4% while server CPU rose 8.7%.
With the Tonic client, first response p50 rose in all 12 blocks. The
[final server control](../evidence/recovered-comparison-20261219/final-fixed.csv)
uses the same clients and schedule. Without whole-write waiting, throughput
changed by −2.4% with the native client (5 of 12 blocks faster) and −0.5%
with the Tonic client (6 of 12 faster).

### Scheduled calls

At 6,500 calls/s the [first run](../evidence/recovered-comparison-20261219/failed-offers.json)
dropped 195 of 10,240 offers at 128 in flight. At a limit of 1,024,
the [next run](../evidence/recovered-comparison-20261219/reviewed-offers.csv)
stopped when the Tonic pair dropped 290. Both runs used experimental builds.

The final comparison kept every run at 128 in flight, with four 1 KiB
replies. Of 368,640 offers, 5,001 overflowed the client queue across
19 runs. All dispatched calls completed. The table counts runs with **no
dropped offers**. Comparing p99 only on these runs would exclude overload.

| Fixed client | Before | Final server | Tonic server |
| --- | ---: | ---: | ---: |
| [Native](../evidence/recovered-comparison-20261219/matched-native.csv) | 2/6 | 3/6 | 2/6 |
| [Tonic](../evidence/recovered-comparison-20261219/matched-tonic.csv) | 2/6 | 4/6 | 4/6 |

### Overload

[All 54 runs](../evidence/recovered-comparison-20261219/overload.csv) overflowed the
client queue. The same baseline client scheduled one second of calls with
four 1 KiB replies and 128 in flight. Values show **completed RPC/s /
dropped offers**, rounded medians. All dispatched calls completed.
These rows include generator limits and cannot establish server capacity.

| Offers/s | Before | Whole writes | Tonic server |
| ---: | ---: | ---: | ---: |
| 32,768 | 32,656 / 64 | 31,543 / 1,170 | 29,331 / 3,328 |
| 65,536 | 53,383 / 11,506 | 59,311 / 5,874 | 60,862 / 4,600 |
| 98,304 | 68,047 / 30,151 | 70,895 / 27,265 | 62,645 / 35,574 |

## Reflection

[Earlier JSON and reflection results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#reflection)
predate the descriptor borrowing changes.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)
