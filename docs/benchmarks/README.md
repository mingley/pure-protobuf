# Benchmarks

[Run locally](running.md) · [RPC cases](../evidence/scheduling-20261219/endpoints/cases.md) · [Codec and kernel cases](../evidence/upload-20261219/cases.md) · [Open work](../gap-audit.md) · [Previous results](../benchmarks-history.md)

December 19–22, 2026 · shared AMD EPYC 9V74 · Linux x86-64 · four CPUs of quota · Rust 1.100 · GCC 14.2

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

[Decoding into reserved space](../evidence/scheduling-20261219/packed/reserved/)
kept allocation counts unchanged and gained 22–32% on shuffled eight-value
reads. The fixed 256-value `int32` read lost every block. This trial also
stays disabled.

A [uint32 trial](../evidence/scheduling-20261219/packed/starts/) read
256 shuffled values 3.104× faster than Before and 2.827× faster than
Prost. Mixed prefixes with uniform tails lost all 12 control blocks.
A check of the final 32 bytes recovered those three cases. The
ascending `int64` read then lost all eight standard blocks and nine
of 12 control blocks. The [alignment control](../evidence/scheduling-20261219/packed/starts/#instruction-alignment)
also lost on ascending IDs and one-byte values. Both patches remain disabled.

[Sharing a continuation mask](../evidence/scheduling-20261219/packed/first/)
cut a fixed eight-value `uint32` read from 92.6 to 85.4 ns, with Prost
at 64.0 ns. It beat Prost on sixteen shuffled values but lost ten of
24 full-read cases. The trial stays disabled.

## Google wire kernel

### Edits of parsed messages

[Before](https://github.com/mingley/pure-protobuf/commit/cd51c093496e60a803c1a5ac35756a1ab6758c82) · [pbrs](https://github.com/mingley/pure-protobuf/commit/e6cf9f4cfd6b99e511960013b03315aa34d2c966) · [Peer versions](../evidence/kernel-edits-20261231/kernel-versions.txt) · [15,000 samples](../evidence/kernel-edits-20261231/kernel.csv.gz) · [Allocation requests](../evidence/kernel-edits-20261231/kernel-alloc.csv)

CPU ns per operation on December 31, 2026, including drop. **Edit** parses,
changes one field and serializes. **Child** changes a field of a child, or
appends to a repeated group. **Tree** reads a nested field after requesting
mutable access. The [study](../evidence/kernel-edits-20261231/) has the
small messages, where C upb leads most cases.

| Work | Before | pbrs | Fast | C | Google | vs Fast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GoogleMessage1 proto2 · edit | 1,742 | 446.4 | 1,213 | 1,404 | 1,704 | 2.72× |
| GoogleMessage1 proto2 · child | 1,746 | 630.7 | 1,214 | 1,412 | 1,706 | 1.92× |
| GoogleMessage1 proto2 · tree | 1,221 | 973.7 | 482.5 | 713.1 | 922.4 | 0.50× |
| GoogleMessage1 proto3 · edit | 1,701 | 449.4 | 1,272 | 1,443 | 1,740 | 2.82× |
| GoogleMessage1 proto3 · child | 1,694 | 610.9 | 1,264 | 1,433 | 1,747 | 2.07× |
| GoogleMessage1 proto3 · tree | 1,200 | 991.4 | 497.9 | 715.3 | 977.2 | 0.50× |
| GoogleMessage2 · edit | 3,169 | 539.2 | 1,549 | 1,974 | 2,486 | 2.87× |
| GoogleMessage2 · child | 3,305 | 1,393 | 1,604 | 2,021 | 2,594 | 1.15× |
| GoogleMessage2 · tree | 2,261 | 1,444 | 584.3 | 1,061 | 1,383 | 0.40× |
| gRPC request · edit | 996.3 | 246.7 | 570.1 | 624.5 | 972.6 | 2.31× |
| gRPC request · child | 1,020 | 358.2 | 579.1 | 630.9 | 1,034 | 1.62× |
| gRPC request · tree | 774.5 | 789.4 | 293.1 | 376.5 | 634.6 | 0.37× |
| gRPC response · edit | 286.2 | 172.5 | 164.4 | 189.4 | 311.7 | 0.95× |
| gRPC response · child | 286.1 | 244.7 | 161.0 | 184.1 | 317.2 | 0.66× |
| gRPC response · tree | 212.3 | 244.7 | 85.1 | 109.7 | 193.6 | 0.35× |

A few edits no longer decode the rest of the message. Anything that needs
the whole tree still does, and FASTTABLE won all ten of those cases.
pbrs led FASTTABLE in 249 of 300 cases and Before in 131. Cloning
untouched small messages slowed from 2.5 to 4.5 ns.

### Previous comparison

The following tables use an earlier revision from December 19.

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
| Small gRPC request · read one field after parse | 50.1 | 49.8 | 40.7 | 40.1 | 82.8 | 0.81× |
| Small gRPC response · read one field after parse | 63.8 | 64.1 | 57.8 | 53.6 | 113.7 | 0.91× |
| GoogleMessage2 · parse | 422.3 | 422.0 | 613.1 | 1,113 | 1,520 | 1.46× |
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

A [separate clone study](../evidence/kernel-short-owners/) changed
half of 1,024 distinct short values. Counting edited headers before
copying cut clone time on glibc from 28.73 to 6.65 µs, with FASTTABLE
at 7.35 µs. The same patch lost all eight blocks against the baseline
after just one edit on both glibc and jemalloc. It stays disabled.

The [allocator replay](../evidence/kernel-short-owners/allocator/) still
found 1,552 allocations or resizes in that half-edited lifetime against
20 for upb. A different [disabled trial](../evidence/kernel-short-owners/sparse/owned/)
keeps two short replacements inline. Median CPU ns on glibc for 1,024
distinct eight-byte values follow. C uses the pinned FASTTABLE decoder.

| Operation | Base | Repeat | Trial | C |
|---|---:|---:|---:|---:|
| Clone after one edit | 1,443.7 | 1,396.1 | 132.9 | 7,564.9 |
| Parse and replace every other value | 43,865.2 | 44,262.6 | 46,551.6 | 8,524.6 |
| Clone after replacing every value | 4,539.1 | 4,570.6 | 5,295.2 | 7,447.1 |

The two-edit peak fell from 44,032 to 11,024 requested bytes. After
three edits the separate [boundary controls](../evidence/kernel-short-owners/sparse/owned/controls/tables.md)
showed just 4/8 wins against both Rust controls on glibc and 5/8 on
jemalloc for parse and edit. C won all 208 parse-and-edit comparisons
in the original matrix.

### Reading a field after parsing

The [short field trials](../evidence/kernel-short-owners/lookup/) remain
disabled. In a 12-block dev-loop, retaining the index of the only field
reduced the tiny request from 50.58 to 36.39 CPU ns. Optimized C upb
took 39.89 and FASTTABLE took 40.79. The tiny response still took
62.75 against 54.75 and 58.12 ns. GoogleMessage1 proto2 typical reads
and GoogleMessage2 tiny clone-and-read slowed against both Rust controls.
All 40 cases and allocation counts are in the linked tables.

A [scalar-only trial](../evidence/kernel-short-owners/scalar/) reproduced
the tiny request improvement, from 49.61 to 36.33 ns. Both typical
GoogleMessage1 parses slowed against each identical control. The tiny
response still lost to both C builds. This patch stays disabled.

### Repeated byte edits

Two disabled storage trials used the same 1,024 distinct eight-byte
values. Median CPU ns on glibc follow. Compare each trial with its own
two baseline runs and C upb 35.1 FASTTABLE. The clone loop repeatedly
copies a prepared source. Page sharing has already frozen that source.

| Trial | Operation | Base | Repeat | Trial | C upb |
|---|---|---:|---:|---:|---:|
| [Promotion](../evidence/kernel-short-owners/sparse/promotion/) | Clone after every value changed | 4,437 | 4,464 | 4,489 | 7,540 |
| [Pages](../evidence/kernel-short-owners/sparse/pages/) | Parse and replace every other value | 43,141 | 43,251 | 26,576 | 8,512 |
| Pages | Clone after replacing every other value | 29,008 | 28,813 | 147 | 7,413 |
| Pages | Clone after every value changed | 4,239 | 4,145 | 146 | 7,301 |

Promotion recovered the cost of cloning a fully edited array but slowed
the third edit. Pages cut the half-edited clone from 1,036 allocation
requests to two. After clearing a fully edited array they held 31,976
bytes until drop, up from 17,032. C won all 208 parse-and-edit pairs
in each primary comparison. Both trials also lost on small inputs.

## gRPC with the same codec

[Before](https://github.com/mingley/pure-protobuf/commit/eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545) · [pbrs](https://github.com/mingley/pure-protobuf/commit/9561e10120e3a81f6d4b37bf705421830df9aaa3) · Tonic 0.14.6 · Prost 0.14.4 · [All nine endpoint pairs](../evidence/scheduling-20261219/readers/prost.csv)

Completed RPC/s over plaintext loopback. One connection, two workers per
endpoint, eight calls in flight and 1 KiB per message. Six blocks reverse
order and swap CPU placements after each pair. **vs Before** is the paired
change in native throughput. **Pair** compares both native endpoints with
both Tonic endpoints. **Server** fixes the client at Tonic. **Client**
fixes the server at Tonic. Ratios use matched blocks, so dividing two
column medians can give a different answer.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 52,676 | 64,410 | 40,871 | +5.0% | 1.625× | 1.019× | 1.166× |
| Server × 2 | 37,549 | 39,107 | 30,571 | +1.6% | 1.303× | 1.069× | 1.286× |
| Server × 4 | 41,041 | 37,902 | 29,888 | −5.2% | 1.210× | 0.994× | 1.177× |
| Server × 8 | 36,210 | 36,432 | 25,041 | −0.1% | 1.421× | 1.095× | 1.433× |
| Server × 128 | 5,455 | 6,093 | 4,501 | +6.9% | 1.342× | 1.274× | 1.034× |
| Client × 8 | 55,631 | 34,302 | 31,254 | −37.4% | 1.062× | 1.119× | 1.195× |
| Client × 128 | 6,798 | 7,021 | 5,404 | +6.5% | 1.334× | 1.084× | 1.144× |
| Ping-pong × 8 | 7,398 | 7,678 | 7,428 | +8.4% | 1.046× | 0.960× | 1.009× |
| Pipelined × 128 | 4,466 | 4,275 | 3,212 | −3.0% | 1.311× | 1.230× | 1.086× |

### Native codec with pbrs-grpc

[All nine endpoint pairs](../evidence/scheduling-20261219/readers/pbrs.csv) · Generated pbrs messages on native endpoints and Prost on Tonic.

| Work | Before | pbrs | Tonic | vs Before | Pair | Server | Client |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 46,745 | 48,392 | 32,580 | +3.5% | 1.526× | 1.166× | 1.344× |
| Server × 2 | 37,458 | 44,854 | 36,265 | +22.5% | 1.375× | 0.993× | 1.168× |
| Server × 4 | 36,016 | 40,865 | 29,698 | +17.0% | 1.358× | 0.997× | 1.289× |
| Server × 8 | 31,895 | 39,502 | 26,619 | +11.4% | 1.382× | 1.010× | 1.357× |
| Server × 128 | 5,824 | 6,323 | 4,829 | −1.8% | 1.309× | 1.143× | 0.993× |
| Client × 8 | 48,910 | 37,657 | 29,398 | −18.2% | 1.246× | 1.094× | 1.399× |
| Client × 128 | 8,051 | 8,384 | 6,039 | −0.5% | 1.282× | 1.293× | 1.197× |
| Ping-pong × 8 | 10,070 | 9,204 | 7,720 | −9.1% | 1.145× | 0.957× | 1.067× |
| Pipelined × 128 | 4,278 | 4,321 | 3,203 | +2.9% | 1.334× | 1.190× | 1.059× |

Both native pairs led Tonic on the nine paired medians. With Prost
four workloads won every block. With generated pbrs six did. Both
pairs won four of six ping-pong blocks. Against Before each pair lost
four workloads. Eight uploads fell 37.4% with Prost and 18.2% with
pbrs. In the [65,536-call repeat](../evidence/scheduling-20261219/readers/uploads.md)
the Prost pair trailed Before by 1.3% (4/8) and generated pbrs by
5.0% (3/8). With Tonic serving, changing just the client cost 5.8%
and 6.4% respectively. Both pairs beat Tonic in all eight longer blocks.

The Prost server trailed Tonic on four replies and ping-pong, winning
two blocks in each case. The generated server trailed on two replies
(3/6), four replies (3/6) and ping-pong (1/6). The Prost client led on
all nine medians but split ping-pong three each way. The generated
client trailed on 128 replies at 0.993× (3/6).

[Block wins, CPU and latency with Prost](../evidence/scheduling-20261219/readers/prost.md) · [Generated pbrs](../evidence/scheduling-20261219/readers/pbrs.md) · [Method and replay](../evidence/scheduling-20261219/readers/)

### Longer checks against the previous native build

The [earlier comparison](../evidence/scheduling-20261219/endpoints/cases.md)
used d8cc6f77 as Before and 445189af as the candidate.

[Eight more blocks](../evidence/scheduling-20261219/endpoints/long.csv) used Prost,
64 warmups and four combinations of previous and current native peers.
The first three deltas compare rates with Before. Changing just one
endpoint leaves the opposite end at Before. Wins count blocks where
changing both helped. CPU compares both pairs on equal call counts,
including warmup. Positive CPU values mean more work.

| Work | Calls per cell | Server only | Client only | Both | Wins | Client CPU | Server CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Unary | 32,768 | +3.7% | +2.6% | +10.4% | 7/8 | −9.6% | −1.6% |
| Server × 128 | 4,096 | −10.0% | +4.9% | +20.4% | 5/8 | −0.2% | −15.3% |
| Client × 8 | 32,768 | +1.9% | −14.9% | −2.6% | 4/8 | −0.7% | −2.9% |
| Client × 128 | 4,096 | −8.8% | +25.3% | −2.0% | 4/8 | −1.7% | +6.5% |
| Ping-pong × 8 | 8,192 | −0.4% | +0.2% | −5.7% | 3/8 | +4.3% | +11.1% |
| Pipelined × 128 | 4,096 | +7.3% | +2.9% | +1.0% | 5/8 | +18.0% | −10.6% |

Unary gained 7.7% in six blocks and 10.4% in the longer run. Ping-pong
moved from +22.7% to −5.7%, and 128 replies from −10.3% to +20.4%.
For 128 uploads, the longer run gained 25.3% when changing only the client
but lost 8.8% when changing only the server. The pair lost 2.0%.
These runs include [correctness changes](../evidence/scheduling-20261219/README.md#http2-regression-checks).
The [earlier same-binary controls](../evidence/upload-20261219/cpu)
show substantial shared-host variation. We cannot attribute the deltas
to an individual change.

These longer runs predate the [indexed admission queue](../evidence/scheduling-20261219/admission-queue/indexed/).
The table below compares 9e188dc0 with 48abf11b on a saturated connection
model including the stream locks. Times are ns per waiter. Each ratio is
a paired median over ten blocks. See [all 28 cases](../evidence/scheduling-20261219/admission-queue/indexed/guarded/release/cases.md)
and the [fat LTO repeat](../evidence/scheduling-20261219/admission-queue/indexed/guarded/lto/cases.md).

| Waiting callers | Operation | Before | Indexed | Speedup |
| ---: | --- | ---: | ---: | ---: |
| 1 | Fill and drain | 63.0 | 50.7 | 1.220× |
| 8 | Cancel and replace | 26.6 | 27.4 | 0.988× |
| 1,024 | Fill and drain | 303.3 | 37.2 | 8.505× |
| 1,024 | Repoll | 36.2 | 9.8 | 3.695× |
| 1,024 | Replace task | 34.6 | 25.9 | 1.345× |
| 1,024 | Cancel and replace | 650.1 | 29.1 | 21.957× |

### Two replies from a fixed Tonic server

One connection, 256 streams, Prost on both ends and two 64-byte replies
10 ms apart unless marked. Rates and first-reply p99 in ms are medians
of six closed-loop runs on December 31. Ratios compare the client at
d6d41640 with 67109277 and Tonic 0.14.6 within each block.

| Calls in flight | pbrs RPC/s | vs previous | vs Tonic | Previous p99 | pbrs p99 | Tonic p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 10,821 | 1.002× | 1.008× | 1.70 | 1.62 | 2.35 |
| 512 | 21,442 | 1.056× | 1.074× | 17.84 | 16.41 | 19.33 |
| 1,024 | 21,478 | 1.059× | 1.075× | 45.72 | 40.97 | 47.99 |
| 512, no pause | 62,141 | 1.067× | 1.331× | 13.66 | 13.21 | 16.33 |

Freed stream slots go to the oldest waiting request, and a few requests
queue on the connection ahead of a free slot. Against the client before
both changes, a separate run at 1,024 was 1.039× on throughput and cut
first-reply p99 from 174.6 to 40.6 ms. Its median rose from 26.2 to 36.1 ms,
with Tonic at 40.1. No scheduled case in the earlier run met the lag limit.

[Method, every case and replay](../evidence/slot-order-20261231/)

Earlier attempts kept the slot open to any caller and stay disabled:
[ordered wakeups](../evidence/scheduling-20261219/readers/ordered/),
[wider probes](../evidence/scheduling-20261219/readers/probes/) and
[waiting for a competing request](../evidence/scheduling-20261219/readers/challenge/).
The [previous comparison](../evidence/scheduling-20261219/readers/peer/cases.md)
ran on another host.

### gRPC-Web trailer frames

The [Web encoder](../evidence/status-trailers-20261222/#web-trailer-allocations)
now returns static bytes for plain success. The 21-byte frame went
from five allocation requests to zero. With repeated metadata the
137-byte frame went from 13 to eight. The 8,681-byte frame fell from
40,347 to 14,995 requested bytes. Counts include reallocations and
exclude base64 conversion and transport.

### Native server with a fixed Tonic client

The [status correction](../evidence/status-trailers-20261222/#native-server)
preserves producer fields. These closed-loop rates are medians of
eight short local runs. The last four columns are medians of paired
ratios from the same blocks. The two old server controls are identical.
Higher throughput and lower p99 help.

| Closed case | Native RPC/s | Tonic RPC/s | vs before | vs repeat | vs Tonic | p99 vs Tonic |
|---|---:|---:|---:|---:|---:|---:|
| empty | 13,797 | 13,118 | 1.002 | 1.028 | 1.016 | 0.926 |
| unary | 34,122 | 31,944 | 0.937 | 1.030 | 1.112 | 0.939 |
| generated | 34,347 | 30,905 | 1.064 | 1.049 | 1.114 | 0.975 |
| tls | 32,364 | 30,177 | 1.065 | 0.988 | 1.057 | 0.958 |
| stream | 40,542 | 41,501 | 0.977 | 1.020 | 0.998 | 0.962 |
| upload | 33,086 | 28,703 | 1.035 | 0.973 | 1.166 | 0.939 |
| ping | 7,350 | 7,464 | 1.009 | 1.080 | 1.030 | 1.068 |

Prost 0.14.4 throughout except the native generated servers, which
use pbrs. Tonic 0.14.6 served the comparison and drove every arm.
Ping-pong had a lower raw rate than Tonic but a higher paired ratio.
Unary, TLS, stream and upload changed direction between controls.
None of the 96 [scheduled windows](../evidence/status-trailers-20261222/cases.md)
met the delivery and lag requirements. The corrected server lost
19,819 dispatched calls under overload and its client dropped 35,167
of 250,000 offers. Tonic lost no dispatched calls but dropped 49,062.

### Server DATA accounting

In a [separate comparison](../evidence/server-readers-20261222/#varying-the-server-limit-and-the-client)
each client offered 187,500 two-reply calls per server under overload.
With the Tonic client the two native default runs lost 13,477 and
11,426 dispatched calls. A 65,536-unit limit and Tonic's 8,388,608-unit
allowance removed dispatched failures but dropped 36,749 and 38,876
offers before dispatch. The native client had no dispatched failures at
any limit. It ends the stream on the short DATA frame. None of the 180
[scheduled windows](../evidence/server-readers-20261222/budgets.md)
met both delivery and lag requirements. Production limits are unchanged.

### Client response registration

The [registration fix](../evidence/registration-20261220/) allows a
waker to reenter the connection during cloning. In eight paired
dev-loop blocks against a fixed Tonic server, upload throughput was
0.957× the old client and 0.930× its identical repeat. TLS was
0.967× and 0.977×. Unary p99 rose 8.0% against the first control and
0.6% against the second. The [ten cases](../evidence/registration-20261220/cases.md)
include CPU, tail latency, placements and all drops. No scheduled
window met both the lag and delivery requirements. Overload p99 was
1.830× Tonic's. This change fixes a deadlock risk.

### Client workers

With a [fixed Tonic server](../evidence/scheduling-20261219/readers/workers/)
and eight 1 KiB uploads per call, one client worker improved both
clients over two. Each row compares the same build on the same two
CPUs over 16 blocks. The server always ran two workers. Rates are
paired medians. CPU and p99 are medians in µs per call.

| Client | One / two RPC rate | Wins | CPU one | CPU two | p99 one | p99 two |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 9561e101 with Prost | 1.226× | 14/16 | 15.11 | 35.02 | 369.4 | 442.9 |
| Tonic with Prost | 1.257× | 16/16 | 25.02 | 51.80 | 440.8 | 584.9 |
| 9561e101 with pbrs | 1.210× | 15/16 | 14.88 | 34.26 | 380.9 | 457.1 |
| Tonic with Prost in the pbrs blocks | 1.275× | 16/16 | 25.94 | 50.58 | 498.3 | 639.7 |

The [full comparison](../evidence/scheduling-20261219/readers/workers/cases.md)
includes eb064ec5 and a second run of the same 9561e101 binary. At
two workers, 9561e101 reached 0.998× eb064ec5 with Prost and 1.015×
with pbrs. Identical builds differed by a median 17.1% and 11.1%.
The previous fixed-server losses did not repeat consistently. The
endpoint tables continue to use equal worker counts.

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

### Connection count

At [41c2c2a1](https://github.com/mingley/pure-protobuf/commit/41c2c2a19764dc5e10869b199115161df9f9e970)
the [one versus four comparison](../evidence/scheduling-20261219/connections.md)
held both endpoints at two workers with eight calls in flight in total.
Four connections helped 35 of 36 paired medians across all combinations
of client and server. The native pair lost 16.9% on the pipeline.
At [equal connection counts](../evidence/scheduling-20261219/pool-peers.md)
the native pair trailed Tonic at four connections on 128 replies (0.771×,
1/8 wins) and 128 uploads (0.874×, 3/8). These dev-loop controls predate
the current matrix. Both client experiments remain disabled.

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

[Rejoining an untouched prefix](../evidence/scheduling-20261219/intact/repeat/)
preserves progress under partial credit. On 0d0fa722 it cut reassembly
from 136.1 to 29.4 MB for zeros and from 130.6 to 19.9 MB for verified
noise. The four 128 KiB throughput ratios ranged from 0.957× to 0.982×
against stock. Smaller replies improved only with the native client.

### Reusing a receive buffer

An [isolated decoder trial](../evidence/scheduling-20261219/rollover/)
avoided growth in six of 14 cases by copying the incomplete prefix.
It stays disabled. Median end-to-end p99 in ms across six fixed-peer
blocks follows. Each RPC exchanges 32 messages. The varied endpoint
runs native before, native with the trial or Tonic, always with Prost.
The other endpoint uses Tonic. Each Tonic control is an independent run.

| Endpoint | Mode | Protobuf bytes | Before | Trial | Tonic | Missed offers before / trial / Tonic |
|---|---|---:|---:|---:|---:|---:|
| Server | Pipeline | 53 | 2.721 | 2.214 | 2.199 | 16 / 0 / 0 |
| Server | Pipeline | 54 | 4.393 | 3.692 | 2.138 | 0 / 15 / 0 |
| Server | Pipeline | 55 | 2.597 | 2.178 | 2.454 | 19 / 0 / 29 |
| Client | Pipeline | 53 | 2.409 | 2.203 | 2.685 | 0 / 0 / 0 |
| Client | Pipeline | 54 | 2.365 | 1.943 | 6.880 | 13 / 5 / 5 |
| Client | Pipeline | 55 | 11.187 | 2.091 | 5.047 | 51 / 0 / 27 |
| Server | Ping-pong | 54 | 4.839 | 6.373 | 6.720 | 0 / 0 / 0 |
| Client | Ping-pong | 54 | 10.486 | 11.165 | 9.360 | 0 / 0 / 0 |

Each arm received 24,000 offers per pipeline row and 6,000 per ping-pong
row. Losses before dispatch and large outliers limit comparisons. The
[full table](../evidence/scheduling-20261219/rollover/peer.md) includes
p50, worst p99, lag, CPU, memory, paired wins and passes under a 20 ms limit.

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

[Pinning the dispatcher](../evidence/scheduling-20261219/dispatcher/)
to one of two client CPUs cut native median dispatch lag from 696.5
to 1.3 µs at 6,500/s. Client CPU per two seconds grew from 477 to
2,411 ms. Of 108 RPC runs, three passed the peak lag check and none
also passed the matching ready-task control. This patch stays disabled.

### Overload

[All 54 earlier overload trials](../evidence/recovered-comparison-20261219/overload.csv)
dropped offers. The [previous comparison](https://github.com/mingley/pure-protobuf/blob/779b6093ae08327239da3fb09d7148b4aa01823d/docs/benchmarks/README.md#overload)
includes the saturation rates and warmup details.

## Reflection

[Earlier JSON and reflection results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#reflection)
predate the descriptor borrowing changes.

## SX workloads

[Previous application workload comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/benchmarks/README.md#sx-workloads) · [Run locally](../../bench/sx/README.md)
