# Benchmarks

[Run locally](running.md) · [RPC cases](../evidence/scheduling-20261219/cases.md) · [Codec and kernel cases](../evidence/upload-20261219/cases.md) · [Open work](../gap-audit.md) · [Previous results](../benchmarks-history.md)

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

A [second trial](../evidence/scheduling-20261219/packed) decoded mixed
32-bit values from a shared mask of the continuation bits. All four
eight-value targets improved in every block. They reached 0.77–0.96×
Prost. Two 256-value reads slowed, and one public vector needed to grow
on its second edit. This change also stays disabled.

A [direct view](../evidence/scheduling-20261219/packed/view) beat Prost
1.13–1.27× on the same four reads. Both singletons slowed. Reading the
field eight times lost all six blocks to both peers. It stays disabled.

## Google wire kernel

[Before](https://github.com/mingley/pure-protobuf/commit/94a5e8b813bac9bb33f4ffdcc0e353599e367a85) · [pbrs](https://github.com/mingley/pure-protobuf/commit/3d7b081a2875b8d0c5a945ed710df6961032a6d3) · [Peer versions](../evidence/upload-20261219/kernel-versions.txt) · [14,000 samples](../evidence/upload-20261219/kernel.csv.gz) · [Allocation requests](../evidence/upload-20261219/kernel-alloc.csv)

CPU ns per operation, including drop. **Fast** is C upb v35.1 with
FASTTABLE. **C** uses the upb sources shipped in Google Rust 4.35.1.
**Google** uses the Rust bindings with upb. All builds validate the same
fixture. The experimental kernel can defer mutable storage and share
immutable data across clones. C upb deep-copies the payloads.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty message · scan | 13.8 | 14.8 | 3.5 | 3.7 | 31.4 | 0.24× |
| Singular eight-byte field · scan | 10.8 | 12.0 | 4.9 | 5.4 | 32.3 | 0.41× |
| One value · scan | 12.8 | 13.2 | 5.9 | 5.9 | 38.3 | 0.45× |
| One value · first edit | 155.4 | 153.9 | 44.1 | 43.6 | 104.6 | 0.29× |
| Empty strings · scan | 905.9 | 331.1 | 607.6 | 618.8 | 7,219 | 1.84× |
| 16 distinct labels · scan | 2,416 | 2,021 | 2,312 | 2,598 | 7,262 | 1.14× |
| Mixed widths · scan | 2,793 | 2,651 | 2,614 | 2,783 | 8,479 | 0.99× |
| Distinct · parse | 515.1 | 550.6 | 5,032 | 9,552 | 14,942 | 9.33× |
| Distinct · scan | 2,114 | 1,478 | 2,358 | 2,607 | 7,463 | 1.62× |
| Distinct · parse and scan | 2,610 | 1,991 | 7,434 | 12,141 | 22,358 | 3.76× |
| Distinct · clone | 19.5 | 19.2 | 7,857 | 5,987 | 16,460 | 404.35× |
| Distinct · first edit | 1,095 | 1,084 | 5,085 | 9,591 | 15,306 | 4.73× |
| Alternating · parse | 19,740 | 20,235 | 23,085 | 28,895 | 39,278 | 1.14× |
| Alternating · scan | 4,525 | 3,459 | 4,734 | 5,177 | 14,399 | 1.36× |
| Alternating · encode | 559.8 | 554.0 | 9,519 | 9,565 | 11,668 | 16.75× |
| Mixed lengths · parse | 18,890 | 20,420 | 18,971 | 27,570 | 38,683 | 0.92× |
| Mixed lengths · scan | 5,763 | 5,468 | 5,448 | 5,849 | 18,771 | 1.01× |
| Mixed lengths · parse and scan | 25,551 | 27,159 | 24,538 | 34,629 | 57,235 | 0.90× |
| Mixed lengths · encode | 8,202 | 8,671 | 10,178 | 10,262 | 12,853 | 1.20× |
| Small GoogleMessage1 proto3 · mutable | 73.7 | 75.5 | 59.7 | 58.3 | 77.9 | 0.80× |
| Small GoogleMessage2 · mutable | 73.4 | 72.6 | 43.2 | 43.9 | 65.3 | 0.60× |
| Small gRPC request · mutable | 90.8 | 88.8 | 41.4 | 40.3 | 59.7 | 0.46× |
| Small gRPC request · read one field after parse | 50.1 | 49.8 | 40.7 | 40.1 | 82.8 | 0.81× |
| Small gRPC response · read one field after parse | 63.8 | 64.1 | 57.8 | 53.6 | 113.7 | 0.91× |
| GoogleMessage2 · parse | 422.3 | 422.0 | 613.1 | 1,113 | 1,520 | 1.46× |
| GoogleMessage2 · mutable | 2,419 | 2,289 | 624.9 | 1,128 | 1,543 | 0.27× |
| GoogleMessage2 · forward | 455.1 | 461.3 | 1,652 | 2,134 | 2,730 | 3.54× |

Distinct uses 1,024 eight-byte strings. Alternating and mixed lengths
interleave 1,024 byte strings and 1,024 UTF-8 strings. Mutable access
constructs an editable tree. A first edit also replaces a byte string.
Requested bytes exclude retained backing storage.

| Won by pbrs | Cases | vs Before | vs Fast | vs C | vs Google |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arrays · parse | 22 | 13 | 19 | 20 | 21 |
| Scan | 22 | 17 | 15 | 17 | 22 |
| Parse and scan | 22 | 19 | 16 | 18 | 22 |
| Clone | 22 | 14 | 22 | 22 | 22 |
| Clone and scan | 22 | 18 | 21 | 22 | 22 |
| First edit | 18 | 9 | 13 | 14 | 15 |
| Encode | 22 | 19 | 22 | 22 | 22 |
| Mixed records · parse | 10 | 7 | 10 | 10 | 10 |
| Parse and read one field | 10 | 3 | 8 | 8 | 10 |
| Parse and compare editable messages | 10 | 9 | 3 | 3 | 10 |
| Parse and compare views | 10 | 5 | 10 | 10 | 10 |
| Parse and request mutation | 10 | 9 | 0 | 0 | 1 |
| Clone | 10 | 9 | 10 | 10 | 10 |
| Clone and read one field | 10 | 7 | 10 | 10 | 10 |
| Clone and compare editable messages | 10 | 5 | 6 | 8 | 10 |
| Clone and compare views | 10 | 4 | 10 | 10 | 10 |
| Clone and request mutation | 10 | 6 | 3 | 5 | 10 |
| Encode | 10 | 2 | 10 | 10 | 10 |
| Encode an editable message | 10 | 5 | 10 | 10 | 10 |
| Parse and forward | 10 | 4 | 10 | 10 | 10 |
| **All operations** | **280** | **184** | **228** | **239** | **267** |

The new iterators keep fixed strides separate from variable ranges.
The [first comparison](../evidence/upload-20261219/kernel-first.csv.gz)
still lost every mixed-width scan to Before. Making the indexed getter
available for inlining helped those scans. Distinct strings reached
1.43× Before and 1.62× FASTTABLE. The mixed-length scan gained 6.9%
over Before, but parsing the same input lost all ten blocks. Parsing
and scanning it together reached 0.94× Before and 0.90× FASTTABLE.

Only 176 of 280 cases reached 1.5× against all three Google builds by
paired median. Thirteen cases fell below 0.95× Before. Nine lost all ten
blocks, including scans of an empty message and a single eight-byte
field. Skipping merge bookkeeping when opening a verified message for
edits helped nine of ten mixed records. FASTTABLE won all ten.
[Live allocations](../evidence/upload-20261219/README.md#live-allocations)
matched Before at parse, mutable access and drop.

[Print all 280 comparisons](running.md#inspect-the-published-data).

## gRPC with the same codec

[Before](https://github.com/mingley/pure-protobuf/commit/81f6bf09dc4cdba57555f91159168395e1c0cc71) · [pbrs](https://github.com/mingley/pure-protobuf/commit/7d65afde2f2a774a9d754d0404891ae4949841eb) · Tonic 0.14.6 · Prost 0.14.4 · [All nine endpoint pairs](../evidence/scheduling-20261219/prost.csv)

Completed RPC/s over plaintext loopback. One connection, two workers per
endpoint, eight calls in flight and 1 KiB per message. Six blocks reverse
order and swap CPU placements after each pair. **vs Before** is the paired
change in native throughput. **Pair** compares both native endpoints with
both Tonic endpoints. **Server** fixes the client at Tonic. **Client**
fixes the server at Tonic. Ratios use matched blocks, so dividing two
column medians can give a different answer.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 70,197 | 60,477 | 37,241 | −14.2% | 1.388× | 1.103× | 1.033× |
| Server × 2 | 39,099 | 41,619 | 28,966 | +3.2% | 1.311× | 1.084× | 1.446× |
| Server × 4 | 35,145 | 38,245 | 31,169 | +6.1% | 1.201× | 1.020× | 1.150× |
| Server × 8 | 31,957 | 30,265 | 26,637 | +0.1% | 1.177× | 1.037× | 1.211× |
| Server × 128 | 6,085 | 7,934 | 4,099 | +9.3% | 1.711× | 1.282× | 1.340× |
| Client × 8 | 52,123 | 37,790 | 25,870 | −10.1% | 1.468× | 1.000× | 1.418× |
| Client × 128 | 7,457 | 5,990 | 6,190 | +5.7% | 1.010× | 0.848× | 1.088× |
| Ping-pong × 8 | 8,468 | 7,516 | 8,372 | −8.4% | 0.965× | 0.983× | 0.911× |
| Pipelined × 128 | 4,147 | 4,082 | 3,191 | +5.5% | 1.287× | 1.198× | 1.165× |

### Native codec with pbrs-grpc

[All nine endpoint pairs](../evidence/scheduling-20261219/pbrs.csv) · Generated pbrs messages on native endpoints and Prost on Tonic.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 76,427 | 50,635 | 35,607 | −26.4% | 1.453× | 1.010× | 1.258× |
| Server × 2 | 39,447 | 41,186 | 32,369 | +8.5% | 1.343× | 1.021× | 1.253× |
| Server × 4 | 43,472 | 35,810 | 30,808 | +4.8% | 1.267× | 0.925× | 1.117× |
| Server × 8 | 30,298 | 29,949 | 24,875 | +5.5% | 1.196× | 1.066× | 1.418× |
| Server × 128 | 6,571 | 5,938 | 4,139 | −13.5% | 1.484× | 1.183× | 0.976× |
| Client × 8 | 56,528 | 42,993 | 28,646 | −20.9% | 1.327× | 1.005× | 1.300× |
| Client × 128 | 6,214 | 6,578 | 5,600 | +12.1% | 1.218× | 1.013× | 1.124× |
| Ping-pong × 8 | 8,082 | 7,211 | 7,353 | −9.5% | 0.948× | 0.984× | 1.092× |
| Pipelined × 128 | 4,492 | 4,562 | 3,451 | −1.8% | 1.315× | 1.236× | 1.271× |

Both pairs trailed Tonic on ping-pong and led by paired median on the
other eight workloads. With Prost, only 128 replies cleared 1.5×.
With pbrs none did. Both pairs regressed against Before on unary,
eight uploads and ping-pong.

With a fixed Tonic server the native client trailed on ping-pong with
Prost and on 128 replies with pbrs. With a fixed Tonic client the
native server trailed on 128 uploads and ping-pong with Prost, and on
four replies and ping-pong with pbrs. The Prost server's eight uploads
rounded to 1.000× with three wins in six blocks.
[All rates, block wins, CPU and call latency](../evidence/scheduling-20261219/cases.md#grpc)

### Longer checks against the previous native build

[Eight more blocks](../evidence/scheduling-20261219/long.csv) used Prost,
64 warmups and four combinations of previous and current native peers.
The first three deltas compare rates with Before. Changing just one
endpoint leaves the opposite end at Before. Wins count blocks where
changing both helped. CPU compares both pairs on equal call counts,
including warmup. Positive CPU values mean more work.

| Work | Calls per cell | Server only | Client only | Both | Wins | Client CPU | Server CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 32,768 | +2.9% | −3.0% | −11.8% | 3/8 | +24.4% | −5.2% |
| Server × 128 | 4,096 | +6.0% | −2.2% | +4.8% | 5/8 | −4.6% | −4.9% |
| Client × 8 | 32,768 | −14.9% | −9.7% | +9.5% | 5/8 | −11.4% | +5.4% |
| Client × 128 | 4,096 | −9.8% | +9.5% | +3.8% | 5/8 | −0.7% | +0.0% |
| Ping-pong × 8 | 8,192 | +1.3% | +17.0% | +7.6% | 5/8 | −1.9% | +5.2% |
| Pipelined × 128 | 4,096 | +1.1% | −0.7% | −2.7% | 4/8 | −8.0% | +1.4% |

Unary lost throughput in both Prost runs. Eight uploads and ping-pong
changed direction. With eight uploads, changing both peers improved
throughput 9.5%, while updating only the client cost 9.7% and updating
only the server cost 14.9%. Pipelining split four blocks each way.
These runs include [correctness changes](../evidence/scheduling-20261219/README.md#http2-regression-checks).
The [earlier same-binary controls](../evidence/upload-20261219/cpu)
show substantial shared-host variation. We cannot attribute the deltas
to an individual change.

### Client workers

With a [fixed 94a5e8b8 server](../evidence/upload-20261219/cpu),
the 41c2c2a1 client lost 10.0% on unary in a separate 12-block
repeat. Even runs of the same binary differed by a median 30.4%.

Another eight blocks varied only the client's worker count within
each release. With one worker instead of two, the measured client's
unary rate rose 92.8% and client CPU fell 65.3%. The rate rose 58.6%
for eight uploads and 21.6% for ping-pong, but fell 20.0% for 128
replies, 6.2% for 128 uploads and 5.5% for pipelining. Both releases
showed the same directions. The standard comparisons keep two workers
per endpoint.

### Longer streams

These earlier checks compare [707e2940](https://github.com/mingley/pure-protobuf/commit/707e2940d8532cd0f8ccd48c90ba9782adf87d4a)
with 779b6093 and Tonic. Each row uses Prost and holds one endpoint fixed for 12 blocks.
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

**Still disabled.** A [fixed client](../evidence/scheduling-20261219/README.md#reassembly-with-a-fixed-client)
received 302 MB per run across 36 calls with 64 × 128 KiB replies.
Waiting to fit an entire write reduced median reassembly from 137.8 to
1.7 MB for zero-filled payloads and from 93.5 to 1.8 MB with noise.
Tonic used 1.0 and 1.6 MB respectively. These server revisions also
differ in other code. The [original comparison](../evidence/recovered-comparison-20261219/copy-128k.csv)
isolated the write change. Its [longer controls](../evidence/recovered-comparison-20261219/edge-fixed.csv)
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

A separate [Linux timerfd experiment](../evidence/upload-20261219/timer)
reduced rejected offers from 852 to 24 per 156,000 ordinary RPCs.
The best complete run still had median dispatch lag equal to 19.5%
of median completion time. Across 25 complete pairs, median client CPU
increased 96% and end-to-end p99 rose in ten. The patch stays disabled.

[Independent dispatch](../evidence/scheduling-20261219/pacing) put the
clock, admission and first poll on another thread sharing the client CPUs.
It eliminated all 52 missed starts in the ready-task control. On actual
RPCs the missed offers rose from 1,006 to 1,125 per 156,000. Native client
to Tonic server at 6,500/s went from 27 to 537. Even the best complete
candidate run spent 13.9% of median completion time in scheduling lag.
Client CPU rose 46% across 15 complete pairs. This trial also stays disabled.

### Overload

[All 54 earlier overload trials](../evidence/recovered-comparison-20261219/overload.csv)
dropped offers. The [previous comparison](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#overload)
includes the saturation rates and warmup details.

## Reflection

[Earlier JSON and reflection results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#reflection)
predate the descriptor borrowing changes.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)
