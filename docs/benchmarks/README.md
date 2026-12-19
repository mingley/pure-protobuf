# Benchmarks

[Run locally](running.md) · [All samples](../evidence/upload-20261219) · [Open work](../gap-audit.md) · [Previous results](../benchmarks-history.md)

December 19, 2026 · shared AMD EPYC 9V74 · Linux x86-64 · four CPUs of quota · Rust 1.100 · GCC 14.2

Times and rates are medians. Speedups are medians of ratios **within each
block**, so dividing the displayed columns can give a different answer.
Above 1× favors pbrs. Win counts use unrounded ratios, including close
results. See [qualification requirements](../benchmark-contract.md) for
dedicated hosts and additional architectures.

## Generated Rust

[Shipping decoder](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85) · Prost 0.14.4 · [Fixed inputs](../evidence/upload-20261219/packed/packed.csv) · [Shuffled inputs](../evidence/upload-20261219/packed/shuffled.csv)

CPU ns per message, including drop. Each full read parses a message and
visits every value. Round trips write a new buffer without visiting fields
first. Shuffling cycles through 128 orders and changes the cache footprint.

| Input | Values | Work | pbrs | Prost | vs Prost |
| --- | ---: | --- | ---: | ---: | ---: |
| Fixed `int32` | 8 | Full read | 85.1 | 65.7 | 0.78× |
| Fixed `int32` | 256 | Full read | 813.1 | 945.4 | 1.16× |
| Fixed `uint32` | 8 | Full read | 90.2 | 60.8 | 0.69× |
| Fixed `uint32` | 256 | Full read | 771.9 | 833.5 | 1.09× |
| Fixed `sint32` | 256 | Full read | 213.5 | 750.0 | 3.58× |
| Shuffled `int32` | 256 | Full read | 2,109 | 2,302 | 1.09× |
| Shuffled `uint32` | 8 | Full read | 101.8 | 68.4 | 0.67× |
| Shuffled `uint32` | 16 | Full read | 148.6 | 137.5 | 0.93× |
| Shuffled `uint32` | 256 | Full read | 2,078 | 1,817 | 0.87× |
| Shuffled `uint32` | 256 | Round trip | 200.5 | 4,148 | 20.60× |
| Shuffled `uint64` | 256 | Full read | 557.7 | 1,083 | 1.93× |
| Shuffled wide | 8 | Full read | 119.0 | 74.5 | 0.63× |
| Shuffled wide | 256 | Full read | 2,535 | 2,483 | 0.98× |

Against Prost the shipping decoder won 10 of 13 fixed parses, 8 reads
and 11 round trips. It won every shuffled parse and round trip but
only 4 of 11 shuffled reads. Eight shuffled wide values were the
weakest full read at 0.63×.

The [disabled decoder](../evidence/upload-20261219/packed/window.patch)
examined up to 64 continuation bits together. Shuffled 256-value
`int32` and `uint32` reads improved 2.52× and 2.74× over shipping
in the eight-block comparison. Fixed `int32` reads of 8 and 256 values
each lost seven blocks. Shuffled `uint64` lost all eight. The raw
files label shipping as `before` and the trial as `pbrs`.

## Google wire kernel

[Before](https://github.com/mingley/pure-protobuf/commit/779b6093ae08327239da3fb09d7148b4aa01823d) · [pbrs](https://github.com/mingley/pure-protobuf/commit/8f51a5d4c3ad061fe711199973c7bf81b60507b6) · [Peer versions](../evidence/kernel-rpc-20261219/kernel-versions.txt) · [14,000 samples](../evidence/kernel-rpc-20261219/kernel.csv.gz) · [Allocation requests](../evidence/kernel-rpc-20261219/kernel-alloc.csv)

CPU ns per operation, including drop. **Fast** is C upb v35.1 with
FASTTABLE. **C** uses the upb sources shipped in Google Rust 4.35.1.
**Google** uses the Rust bindings with upb. All builds validate the same
fixture. The experimental kernel can defer mutable storage and share
immutable data across clones. C upb deep-copies the payloads.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One value · scan | 13.5 | 13.4 | 5.9 | 6.2 | 38.5 | 0.44× |
| One value · first edit | 151.1 | 155.2 | 44.2 | 43.4 | 105.7 | 0.29× |
| Empty strings · scan | 1,160 | 883.2 | 608.4 | 606.1 | 6,937 | 0.68× |
| Distinct · parse | 499.8 | 499.0 | 5,035 | 9,638 | 14,305 | 10.13× |
| Distinct · scan | 2,499 | 2,151 | 2,327 | 2,620 | 7,364 | 1.10× |
| Distinct · parse and scan | 2,989 | 2,682 | 7,361 | 12,119 | 22,114 | 2.78× |
| Distinct · clone | 19.5 | 19.1 | 7,856 | 6,094 | 15,962 | 414.03× |
| Distinct · first edit | 1,029 | 1,051 | 5,027 | 9,547 | 14,607 | 4.80× |
| Alternating · parse | 26,105 | 20,459 | 23,086 | 29,601 | 39,711 | 1.12× |
| Alternating · scan | 4,959 | 4,743 | 4,765 | 5,281 | 14,513 | 1.01× |
| Alternating · encode | 556.8 | 562.1 | 9,886 | 9,772 | 11,580 | 17.75× |
| Mixed lengths · parse | 26,159 | 19,323 | 19,129 | 27,574 | 38,302 | 0.98× |
| Mixed lengths · encode | 8,111 | 8,097 | 9,945 | 9,867 | 12,284 | 1.24× |
| Small GoogleMessage1 proto3 · mutable | 97.2 | 76.5 | 60.6 | 58.5 | 77.8 | 0.80× |
| Small GoogleMessage2 · mutable | 93.5 | 74.1 | 42.8 | 43.8 | 64.8 | 0.58× |
| Small gRPC request · mutable | 82.4 | 83.1 | 39.3 | 39.1 | 57.2 | 0.47× |
| GoogleMessage2 · parse | 416.9 | 416.2 | 609.2 | 1,135 | 1,528 | 1.46× |
| GoogleMessage2 · mutable | 2,408 | 2,362 | 603.2 | 1,130 | 1,532 | 0.26× |
| GoogleMessage2 · forward | 461.2 | 455.3 | 1,648 | 2,135 | 2,734 | 3.60× |

Distinct uses 1,024 eight-byte strings. Alternating and mixed lengths
interleave 1,024 byte strings and 1,024 UTF-8 strings. Mutable access
constructs an editable tree. A first edit also replaces a byte string.
Requested bytes exclude retained backing storage.

| Won by pbrs | Cases | vs Before | vs Fast | vs C | vs Google |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arrays · parse | 22 | 9 | 19 | 20 | 21 |
| Scan | 22 | 19 | 10 | 11 | 22 |
| Parse and scan | 22 | 19 | 15 | 17 | 22 |
| Clone | 22 | 17 | 22 | 22 | 22 |
| First edit | 18 | 5 | 13 | 14 | 15 |
| Encode | 22 | 14 | 22 | 22 | 22 |
| Mixed records · parse | 10 | 4 | 10 | 10 | 10 |
| Parse and request mutation | 10 | 6 | 0 | 0 | 1 |
| Parse and forward | 10 | 7 | 10 | 10 | 10 |

The decoder now keeps both repeated fields available between short tags.
Alternating and mixed-length parses sped up by 1.27× and 1.36× against
Before, winning all ten blocks each. Earlier builds disagreed about
whether those parses improved. See the [first run](../evidence/kernel-rpc-20261219/kernel-first.csv.gz)
and [clone fix](../evidence/kernel-rpc-20261219/kernel-clone.csv.gz).

Across 280 cases pbrs won **191 against Before** and **223 against
FASTTABLE**. Eight cases fell below 0.95× against Before. Five lost
all ten blocks, including scanning 16 labels and requesting mutable
access to both gRPC response sizes. FASTTABLE still won every mixed
parse followed by mutable access and 12 of 22 standalone scans.

[Print all 280 comparisons](running.md#inspect-the-published-data).

## gRPC with the same codec

[Before](https://github.com/mingley/pure-protobuf/commit/779b6093ae08327239da3fb09d7148b4aa01823d) · [pbrs](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a) · Tonic 0.14.6 · Prost 0.14.4 · [All nine endpoint pairs](../evidence/kernel-rpc-20261219/prost.csv)

Completed RPC/s over plaintext loopback. One connection, two workers per
endpoint, eight calls in flight and 1 KiB per message. Six blocks reverse
order and swap CPU placements after each pair. **vs Before** gives the paired change
in native throughput. **Pair** compares both
native endpoints with both Tonic endpoints. **Server** uses a fixed Tonic
client. **Client** uses a fixed Tonic server.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 48,306 | 48,960 | 30,623 | 0.0% | 1.59× | 1.13× | 1.42× |
| Server × 2 | 36,326 | 40,442 | 32,431 | +7.3% | 1.23× | 0.93× | 1.18× |
| Server × 4 | 38,627 | 37,906 | 30,124 | +3.4% | 1.36× | 1.05× | 1.27× |
| Server × 8 | 33,042 | 33,952 | 27,193 | +8.2% | 1.20× | 1.02× | 1.25× |
| Server × 128 | 5,488 | 6,410 | 3,856 | +20.4% | 1.76× | 1.48× | 1.23× |
| Client × 8 | 39,442 | 36,486 | 29,582 | −9.1% | 1.20× | 1.01× | 1.35× |
| Client × 128 | 6,695 | 6,833 | 5,817 | −4.2% | 1.15× | 1.01× | 0.94× |
| Ping-pong × 8 | 9,138 | 8,278 | 8,246 | −9.1% | 1.09× | 0.93× | 0.89× |
| Pipelined × 128 | 4,241 | 4,056 | 3,294 | −9.5% | 1.33× | 1.14× | 1.06× |

### Native codec with pbrs-grpc

[All nine endpoint pairs](../evidence/kernel-rpc-20261219/pbrs.csv) · Generated pbrs messages on native endpoints and Prost on Tonic.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 73,572 | 62,348 | 34,053 | −1.4% | 1.89× | 0.99× | 1.25× |
| Server × 2 | 39,011 | 37,244 | 33,243 | −2.8% | 1.15× | 0.97× | 1.20× |
| Server × 4 | 37,167 | 40,593 | 28,933 | +14.1% | 1.43× | 1.04× | 1.47× |
| Server × 8 | 42,335 | 40,403 | 25,710 | −7.7% | 1.48× | 1.01× | 1.25× |
| Server × 128 | 5,652 | 5,575 | 4,521 | +0.8% | 1.39× | 1.24× | 1.40× |
| Client × 8 | 43,254 | 54,276 | 32,108 | +13.0% | 1.79× | 1.04× | 1.39× |
| Client × 128 | 6,962 | 6,313 | 5,573 | +0.2% | 1.11× | 1.04× | 1.10× |
| Ping-pong × 8 | 7,819 | 7,976 | 7,296 | −0.8% | 1.14× | 1.06× | 1.15× |
| Pipelined × 128 | 4,456 | 4,416 | 3,369 | −8.5% | 1.33× | 1.06× | 1.10× |

Both pairs beat Tonic in all nine workloads by paired median. Each
improved on Before in **four of nine**. Pipelined throughput fell by
9.5% with Prost and 8.5% with pbrs. Eight-message uploads moved in
opposite directions, down 9.1% with Prost and up 13.0% with pbrs.

With a fixed Tonic client, both native servers lost the two-reply case.
With a fixed Tonic server the native Prost client lost the 128-message
upload and ping-pong cases.
These shared-host runs varied in absolute rate, including between the
two Tonic controls. Compare matched blocks within each table.

### Longer checks against the previous native build

[Eight more blocks](../evidence/kernel-rpc-20261219/factorial.csv) used
Prost with 64 warmup RPCs and all four combinations of previous and
current native peers. Each column gives the paired change in RPC/s
against the previous native pair. The server-only and client-only columns
keep the other endpoint at Before. Wins count blocks where changing both helped.

| Work | Calls per cell | Server only | Client only | Both | Wins |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unary | 32,768 | −1.6% | +33.1% | +12.4% | 6/8 |
| Server × 128 | 4,096 | −8.8% | −9.4% | −11.8% | 3/8 |
| Client × 8 | 32,768 | −5.6% | −12.9% | −15.4% | 1/8 |
| Client × 128 | 4,096 | −13.5% | −5.9% | −3.5% | 3/8 |
| Ping-pong × 8 | 8,192 | −1.7% | −6.6% | +1.4% | 4/8 |
| Pipelined × 128 | 4,096 | −2.3% | −3.3% | −5.3% | 3/8 |

The 8-message upload loss persisted. With both endpoints changed, client
CPU time rose 25.3% for the same call count. Changing only the client
increased its CPU time by 22.2%. Process CPU includes warmup. The
short-run 128-reply gain reversed and ping-pong split four blocks each
way. These repeats cannot isolate an individual code change.

### Longer streams

Each row uses Prost and holds one endpoint fixed for 12 blocks.
[Uploads](../evidence/kernel-rpc-20261219/uploads.csv) use 16,384 RPCs
of 128 × 1 KiB per cell. [Replies](../evidence/kernel-rpc-20261219/transfers.csv)
use 432 RPCs of 64 × 128 KiB. Columns show RPC/s for the endpoint
that changed. Wins count blocks faster than Before.

| Work | Fixed endpoint | Before | pbrs | Tonic | vs Before | Wins | vs Tonic |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Uploads | Tonic server | 6,565 | 6,864 | 5,961 | −0.1% | 5 | 1.11× |
| Replies | Before client | 192 | 183 | 183 | −0.1% | 6 | 0.99× |
| Replies | Tonic client | 180 | 191 | 192 | +2.0% | 7 | 0.94× |

The short upload test with a fixed Tonic server gave the native client
0.94× Tonic's rate for 128 messages. In the longer run the native
client won 10 of 12 blocks against Tonic. For large replies, the
native server trailed Tonic with both fixed clients.

### HTTP/2 DATA fragmentation

**Earlier experiment, still disabled.** Waiting to fit an entire write
reduced client reassembly from 135,077,940 to 1,441,880 bytes for
[36 calls with 64 × 128 KiB replies](../evidence/recovered-comparison-20261219/copy-128k.csv).
This counts bytes appended to the client buffer. The
[longer controls](../evidence/recovered-comparison-20261219/edge-fixed.csv)
lost throughput with both fixed clients. The writer still sends a prefix
when the full message cannot fit. See the [full earlier study](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#http2-data-fragmentation)
for the original patch, TLS, compression and alternate sizes.

### Scheduled calls

**No valid latency ranking.** [108 untraced runs](../evidence/upload-20261219/scheduled.csv)
tested all nine endpoint pairs. Before and Tonic ran at [94a5e8b8](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85).
The second native build ran at [8d143e42](https://github.com/mingley/pure-protobuf/commit/8d143e42eecc06889c7a6dbcf983b0f4760135c4)
before the client wake and blocked DATA changes. All used Prost,
four 1 KiB replies, one connection and 128 permits. Each rate has
six blocks. Cells report offers rejected locally and runs with
complete delivery. Every dispatched call completed.

| Client → server | Rejected / 30,720 at 3,250/s | Complete | Rejected / 61,440 at 6,500/s | Complete |
| --- | ---: | ---: | ---: | ---: |
| Before → Before | 86 | 5/6 | 281 | 4/6 |
| Before → pbrs | 297 | 3/6 | 1,194 | 2/6 |
| Before → Tonic | 66 | 3/6 | 1,167 | 2/6 |
| pbrs → Before | 67 | 5/6 | 1,160 | 2/6 |
| pbrs → pbrs | 128 | 5/6 | 1,342 | 1/6 |
| pbrs → Tonic | 349 | 3/6 | 191 | 5/6 |
| Tonic → Before | 220 | 4/6 | 648 | 4/6 |
| Tonic → pbrs | 313 | 4/6 | 1,561 | 1/6 |
| Tonic → Tonic | 202 | 4/6 | 1,933 | 1/6 |

Of 829,440 offers, 11,205 missed dispatch. In the 58 runs without
losses, median scheduling lag reached 71–83% of median completion
latency. All exceeded the [10% limit](../benchmark-contract.md).

A [separate trace](../evidence/upload-20261219/README.md#active-calls-when-the-first-offer-fails)
followed each permit at the first rejection. Of 1,280 active calls
in the ordinary runs, 554 were waiting to start and 726 had started
without validating a reply. With deliberately delayed replies,
all 256 active calls had seen their first reply.

### Overload

[All 54 earlier overload trials](../evidence/recovered-comparison-20261219/overload.csv)
dropped offers. The [previous comparison](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#overload)
includes the saturation rates and warmup details.

## Reflection

[Earlier JSON and reflection results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#reflection)
predate the descriptor borrowing changes.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)
