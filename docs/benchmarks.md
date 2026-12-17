# Benchmarks

[**Performance at a glance**](benchmarks/README.md) · [Run the benchmarks](benchmarks/running.md) · [Qualification](scoreboard.md)

| Comparison | Local result · December 14–16, 2026 |
| --- | --- |
| [Read shared fixed32 vs Prost](evidence/packed-fixed-shared/README.md) | Parse and sum 64 KiB in **2.93 µs** vs 22.05 µs. All 80 fixed32 cases cleared 1.5× in 16 elapsed-time pairs. |
| [Rust bindings vs Prost](benchmarks/README.md#generated-rust) | 70 pbrs wins, 60 Prost wins, 10 mixed |
| [gRPC vs Tonic](benchmarks/README.md#grpc-with-the-same-codec) | Both endpoints, plaintext unary at eight in flight, 82,023 vs 47,400 RPC/s with p99 of 259 vs 456 µs |
| [SX workloads](benchmarks/README.md#sx-workloads) | 34/50 measured against Rust peers, pending full same-host runs |
| [Google kernel · parse CPU vs C upb](benchmarks/README.md#google-wire-kernel) | 2.37× for 256 booleans, 1.25× for 120 mixed-width integers and 0.45× for 256 fixed64 values |
| [Google kernel · deep clone CPU vs C upb](evidence/kernel-neighbor-copies/README.md) | 5.28× for 256 fixed64 values. For 1,024 eight-byte values, 1.58× with draws from 32 labels, 0.37× with 512 pairs and 0.24× with all distinct |
| [Reflection vs prost-reflect](benchmarks/README.md#reflection) | 16 ignored fields took 2,729 vs 1,242 ns p50 |
| [Setup costs](benchmarks/README.md#changes-since-the-endpoint-benchmarks) | [Repeated unary calls](evidence/cl-09e/README.md) used 13.43 → 12.03 client allocations per RPC at eight in flight |

[**1.5× coverage by peer**](benchmarks/README.md#target-coverage) · [57 parses and 57 clones](evidence/kernel-neighbor-copies/table.md) · [Clone with jemalloc](evidence/kernel-neighbor-copies/allocator.md) · [Write](evidence/kernel-packed-writes/int64-size/README.md) · [Packed IDs](evidence/packed-first-write-20261216/README.md) · [Setter tradeoff](evidence/packed-inline-20261216/README.md) · [Nested builders](evidence/child-setters/README.md) · [Upload buffers](evidence/cl-09c/README.md)

## SX results

A [separate edit test](evidence/sx-packed-mutation/README.md) found the
first write after appending to every record on SX Large took 4.91–5.19%
less median elapsed time. The combined copy, append, write and drop
remained slower than Prost 0.14.6 on CPU. A [cache trial](evidence/sx-packed-write-traffic/README.md) saved 942 requests but raised cached-write instructions. The [second cache trial](evidence/sx-packed-cached-write/README.md) still raised work per replay. [Three later variants](evidence/sx-packed-replay/README.md) also missed at least one control. Standard SX scores are unchanged.

**December 16, 2026 · local dev-loop · [Reproduce](../bench/sx/README.md) · [Coverage of all 50 cases](gap-audit.md#sx-benchmark-coverage)**

With 128 in flight on one server core, [pbrs-grpc at `3f13d5a`](evidence/sx-server/README.md)
reached **1.54–2.66× Tonic 0.14.9's throughput** on the paired medians
across unary and bidirectional echo, plaintext and TLS. Across both
loads, 3/8 reached 1.5× in every repeat. None reached 2× in every repeat.
With one TLS stream in flight,
Tonic led 24,084 to 23,233 exchanges/s. Both the codec and server vary.
A [follow-up buffer experiment](evidence/sx-frame-growth/README.md)
cut requested bytes but lost throughput in all four stream workloads.
A [second trial](evidence/sx-frame-growth/reserve/live/README.md)
saved 67 B per single-flight plaintext exchange, but saturated
plaintext p99 rose in all four pairs. We kept the original decoder.

[The pbrs-grpc client at `c360bdf`](evidence/sx-client/README.md)
led Tonic in **7/8 paired throughput medians** and raw h2 in **3/8**
against the same one-core Tonic server.
One plaintext stream lost all three repeats, with a median of 24,027
exchanges/s against Tonic's 28,622. In [six more pairs](evidence/sx-client-stream/README.md),
pbrs won three. Its median rate remained lower despite fewer client
instructions in separate profiles. With [grpc-go as the fixed server](evidence/sx-client-go/README.md),
the client at `d4465f7` led Tonic in 7/8 paired medians and 15/24 pairs.
It led raw h2 in 3/8 paired medians. Neither run reached 1.5× Tonic’s
throughput in every repeat of any workload.
The [CPU report](benchmarks/running.md#find-the-largest-gaps) covers 48
pairs against raw h2. pbrs used less client CPU in 6/24 with Tonic as
the server and 7/24 with grpc-go.
The [unary follow-up at `071d571`](benchmarks/README.md#unary-client-update)
led in 12/16 pairs and lost three of four plaintext comparisons at 128
calls in flight.

With [three cores for grpc-go and one per client](benchmarks/README.md#unary-client-update),
`af77c38` led Tonic 0.14.9 in all 16 throughput pairs. The four paired
medians were 1.11–1.42× Tonic. [The two before/after runs](evidence/cl-09i/README.md)
track bytes, CPU, rate and p99 independently. [Isolating the changes](evidence/cl-09i/split/README.md)
found savings of 360 and 936 bytes at call construction. Both experiments
had higher paired median client CPU and p99 at one in flight over TLS.
The native SX client remains untested.

[pbrs at `853f2df`](evidence/sx-child-windows/README.md#standard-sx-results)
led Prost 0.14.6 in **10/10 Rust codec cases and 60/60 paired repeats**
on reconstructed SX inputs. **6/10 cases reached 1.5× in every repeat.**
Of 60 pairs, 42 reached 1.5× and 17 reached 3×. Only `Numbers`
decode and encode did so by median in both orders. Its packed arrays
can stay unread. `Large` encode measured **2.94–3.07×** on unchanged
messages with a reusable buffer. `Large` decode was closest at
**1.10–1.18×**, followed by `Nested` decode at **1.17–1.18×**.

[Reading every field at `f85ece5`](evidence/sx-inline-strings/README.md)
changes the result. On shared `Nested` input, regenerated bindings
cut p50 from **861.5 to 671 ns** vs **691 ns** for Prost. Across the
four [full reads](benchmarks/README.md#reading-every-sx-field), none of 24 pairs
reached 1.5×. Prost led the other three cases,
including `Large` from a slice at 285.7 µs vs 289.5 µs. Run
`python3 -B docs/benchmarks/targets.py --sx-reads` to rebuild the table. The [cold child experiment](evidence/sx-record-read/README.md)
stays on hold because it slowed slice forwarding.

The new [packed `uint32` reader](evidence/sx-count-read/README.md#where-the-requests-went)
cut first-read requests from **1,025 to 1,000**. It lowered first-read
p50 by about **10.5%** on both inputs. The standard decoder leaves
those arrays unread. After a full read pbrs still retained **482,128
vs 210,265 bytes** for slices. [Tail results varied](evidence/sx-count-read/README.md#which-results-repeated).

We kept boxed child messages. A [private inline layout](evidence/sx-child-storage/README.md)
cut `Large` full-read p50 by 10–12% in paired rechecks but used
**16,000 extra bytes** when all 1,000 leaves were absent.
[Preallocating a short list](evidence/sx-child-reserve/README.md)
saved one request on eight children but slowed slice parsing on ten
by 2.83% at p50. The parser keeps its existing growth policy.

Reading, editing and writing `Large` took **6,418 requests vs 4,226**
with a fresh output buffer. Forwarding it untouched took **4,018 vs
3,826**. See the earlier [forward](evidence/sx-record-forward/README.md)
and [edit](evidence/sx-record-edit/README.md) comparisons. The
[1,024-byte string write control](evidence/sx-strings-runs/screen/README.md#what-changed-for-writes)
also remains open.

[Earlier codec results](evidence/sx-count-read/README.md#standard-sx-results) ·
[Cost of reading the packed counts](evidence/sx-record-counts/README.md)

[Server writes during handler waits](evidence/rx-10v/worker/README.md) · [Client load generator delays](evidence/cl-09p/lag/README.md) · [Kernel allocation profiles](evidence/kernel-distinct-owners/README.md)

## Cost of a new RPC and a packed message

**December 16, 2026 · local dev-loop** · [gRPC compatibility checks](evidence/sv-09a/README.md#compatibility-checks)

| Operation | Previous pbrs | Updated pbrs | What to watch |
| --- | ---: | ---: | --- |
| [Set an 80-byte boxed string](evidence/owned-string-inputs/README.md) | 22.29 ns | 13.63 ns | CPU for build and drop. One fewer allocation. Prost took 11.00 ns. |
| [Set a borrowed 26-byte string](evidence/owned-string-inputs/README.md) | 11.32 ns | 12.05 ns | Paired CPU rose 5.8%. Prost took 13.07 ns. |
| [Clone empty gRPC metadata](evidence/grpc-empty-metadata/README.md) | 21.55 ns | 2.52 ns | Median CPU. Saves one 96-byte allocation. Populated text reads stayed near 21 ns. |
| [Construct a gRPC response](evidence/grpc-empty-metadata/README.md) | 15.03 ns | 9.59 ns | Includes drop. Request construction moved from 11.25 to 10.86 ns. |
| [First encode of an empty message](evidence/typed-serialize-20261216/empty/README.md) | 9.12 ns | 1.71 ns | Median CPU, 48/48 improvements. Prost took 0.69 ns. |
| [First encode and immediate access to 80 bytes](evidence/typed-serialize-20261216/empty/README.md#reading-the-bytes-immediately) | 13.17 ns | 13.81 ns | Paired CPU rose 3.2%. Prost took 19.51 ns. |
| [Google-generated empty parse](evidence/kernel-packed-decode/empty-root/README.md) | 4 requests | 4 requests | Held the two-request trial after a scalar took 3.3% more instructions. |
| [Parse two runs of eight IDs](evidence/packed-short-20261216/README.md) | 135.79 ns | 135.79 ns | Held the 99.62 ns trial. Prost took 92.83 ns and first-write CPU rose by 3.32%. |
| [Build and serialize 16 IDs](evidence/packed-first-write-20261216/README.md) | 85.23 ns | 79.12 ns | Generated Rust, first write. Prost took 77.39 ns. |
| [Unary call future](evidence/cl-09i/README.md) | 5,176 B | 5,176 B | Held the 3,880 B trial. Single-call TLS lost 7/8 pairs and 3/4 in the [Tonic control](evidence/cl-09i/README.md#does-the-tls-loss-also-affect-tonic). |
| [Client upload buffer](evidence/cl-09a/README.md), default queue | 4,608 B | 1,152 B | Initial buffer only. Concurrent refill can cost one extra growth. |
| [New upload / bidi RPC](evidence/sv-09a/README.md), server allocations | 8 / 9 | 7 / 8 | Poll frames grew by 704 / 3,856 B. Timing was inconclusive. |
| [Closed upload](evidence/cl-09c/README.md), 16 queued 54-byte messages | 23 | 21 | Client allocation requests per upload. |
| [Kernel re-encode](evidence/kernel-packed-writes/int64-size/README.md), 120 packed int64s | 337 ns | 297 ns | CPU per fresh write. C upb took 341 ns. Requested bytes fell from 667 to 163. |
| [Kernel wire size](evidence/kernel-packed-writes/int64-size/README.md#size-without-writing), 120 packed int64s | 204 ns | 131 ns | Median CPU per `serialized_len()` in a batch of 1,024 calls, compared with `b4c4ea1`. |
| [Cycle through 256 fixed64 values](evidence/kernel-indexed-set/held/README.md) | 4.20 ns | 2.00 ns | CPU per edit holding one mutable view. Typed C upb took 1.39 ns. |
| [Replace the first of 256 fixed64](evidence/kernel-indexed-set/README.md) | 101.25 ns | 3.55 ns | CPU per edit through Google-generated bindings. Typed C upb took 1.63 ns. |
| [Kernel parse](evidence/kernel-packed-decode/short-tail/README.md), 64 one-byte int64s | 259 ns | 201 ns | CPU per fresh parse and drop. C upb used 199 ns. At 256 values Rust reached 1.42× C. |
| [Parse 1,024 empty byte strings](evidence/kernel-neighbor-copies/table.md) | 519 ns | 520 ns | C upb took 9,775 ns. Rust reached 1.5× in 48/48 pairs. |
| [Parse 1,024 × 8 B, 26 distinct](evidence/kernel-neighbor-copies/table.md) | 4,900 ns | 4,890 ns | C upb took 10,115 ns. Rust reached 1.5× in 47/48 pairs. |
| [Parse 1,024 × 8 B, draws from 32 labels](evidence/kernel-neighbor-copies/table.md) | 5,046 ns | 5,080 ns | C upb took 10,089 ns. Rust reached 1.5× in 47/48 pairs. |
| [Parse 1,024 × 8 B, all distinct](evidence/kernel-neighbor-copies/table.md) | 21,789 ns | 21,937 ns | C upb took 10,017 ns. Rust reached 1.5× in 0/48 pairs. |
| [Parse 1,024 values, every eighth empty](evidence/kernel-neighbor-copies/table.md) | 20,117 ns | 20,054 ns | C upb took 10,156 ns. Rust reached 1.5× in 0/48 pairs. |
| [Clone 1,024 × 8 B, 26 distinct](evidence/kernel-neighbor-copies/table.md) | 3,251 ns | 3,259 ns | C upb took 6,613 ns. Rust reached 1.5× in 48/48 pairs. |
| [Clone 1,024 × 8 B, draws from 32 labels](evidence/kernel-neighbor-copies/table.md) | 4,058 ns | 4,065 ns | C upb took 6,523 ns. Rust reached 1.5× in 43/48 pairs. |
| [Clone 1,024 × 8 B, all distinct](evidence/kernel-neighbor-copies/table.md) | 27,351 ns | 27,408 ns | C upb took 6,572 ns. Rust reached 1.5× in 0/48 pairs. |
| [Clone 1,024 × 8 B, 512 adjacent pairs](evidence/kernel-neighbor-copies/table.md) | 19,036 ns | 17,491 ns | C upb took 6,538 ns. Rust reached 1.5× in 0/48 pairs. |
| [Clone 256 fixed64 values](evidence/kernel-neighbor-copies/table.md) | 176 ns | 177 ns | C upb took 935 ns. Rust reached 1.5× in 48/48 pairs. |
| [Parse 256 fixed64 values](evidence/kernel-neighbor-copies/table.md) | 208 ns | 211 ns | C upb took 96 ns. Rust reached 1.5× in 0/48 pairs. |

Against [C upb 35.1](benchmarks/README.md#google-wire-kernel), pbrs
led on booleans at 2.37× for parse and 1.82× for write. Both fixed-width
writes were close. C led on mixed messages.
[Six fixed64 loops](evidence/kernel-fixed-storage/fixed64/README.md)
lost every pair against the existing Rust loop. The minimum target is 1.5× on each.
Server setup savings occur once per RPC. SX counts exchanges
on open streams, so setup savings cannot explain its throughput results.

[Reusing minimal grpc-go replies](evidence/cl-09h/README.md)
removed the [two metadata boxes](evidence/cl-09g/README.md) and most
header map clones. At one in flight the client used 3 allocation requests
per call on plaintext and 6 on TLS, down from 10 and 13. The [SX timings](benchmarks/README.md#sx-workloads)
use separate runs with profiling off.

## Prost and Tonic results

**Protobuf · December 14, 2026** · [Source `754d694`](https://github.com/mingley/pure-protobuf/commit/754d694109c62f02c819677773a38f73bf65f70b) · [Reproduce the comparison](evidence/readme-20261214/README.md#reproduce-the-comparison)

pbrs was faster than Prost 0.14.4 in all three runs on 70
of 140 comparisons. Prost won 60, and 10 varied. Decoding and summing
256 packed IDs took 248 ns with pbrs and 767 ns with Prost. Decoding and
reading a generated Person took 325 ns and 256 ns respectively.
[All five operations and 28 fixtures](evidence/readme-20261214/README.md#all-28-message-fixtures)

**gRPC · December 16, 2026** · [Source `a1ee165` and full matrix](evidence/grpc-endpoints-20261216/README.md)

With Prost at both ends and eight calls in flight on plaintext loopback,
pbrs-grpc completed 82,023 unary RPC/s at 259 µs p99. Tonic 0.14.6 completed
47,400 at 456 µs p99. The native client saw lower four-reply p99 with
the Tonic server in all eight plaintext and TLS blocks.
A [separate client test](evidence/cl-09f/README.md) with a fixed Tonic
server measured 1.25× paired TLS throughput for pbrs across 12 blocks.
[First reply timing](evidence/rx-10f/README.md) and
[task polls by endpoint](evidence/rx-10g/README.md) narrow the search
to the delay before response headers and the first message.
[Timing each stream](evidence/rx-10h/README.md) found longer waits
for HTTP/2 acceptance and from first poll to header submission, even
when the full request had arrived.
[Splitting the polls](evidence/rx-10i/README.md) located the second wait
before the handler. In a follow-up, all 851 delayed handlers with request
DATA already observed entered `select!` with no Tokio task budget left.
[Counting the charges](evidence/rx-10j/README.md) found that write readiness
used the last unit most often. Avoiding the final empty receive failed the
eight-slot and two-connection latency checks.
[Socket traces](evidence/rx-10k/README.md) matched all 30,956 stock grants
to actual writes. A larger buffer reduced eight-slot calls from 17,416 to
10,181 but missed the untraced throughput and p99 goals.
[Two traces of first replies](evidence/rx-10p/README.md) found
little overlap between slow calls and deferred older streams.
Tonic had the lower first-reply p99 in 20 of 24 untraced pairs at eight slots.
[Recording deadlines at admission](evidence/sv-09f/README.md) reduced
server instructions by 2.12–6.61% across six finite-timeout cases.
[Client waiter
reuse](evidence/cl-09k/README.md) saved 0.715% and was held back.
These instruction counts do not update the throughput results.
[Compare CPU and allocations](evidence/grpc-endpoints-20261216/README.md#plaintext)
or [check scheduling lag before using the earlier offered rates](evidence/grpc-endpoints-20261214/README.md#scheduled-load).

**Runtime reflection · December 15, 2026** · [Real schemas at `2d78c9d`](evidence/reflection-field-maps/README.md) · [Parse controls at `073a4bf`](evidence/reflection-shared-cache/README.md)

[Dynamic JSON at `55d06dc`](evidence/reflection-json-ignored/README.md#complete-reads)
skipped an unknown object in **591 ns at p50**, down from 1,022–1,027 ns
for the complete read (dev-loop). Allocation requests fell from 23 to 14.
prost-reflect took 331–341 ns and four requests. With unknown fields
allowed, a single known integer took 220 ns, up from 210–211 ns.
[See the controls and tail latency](evidence/reflection-json-ignored/README.md#timing-checks).

On [missing field names at `6adfc05`](evidence/reflection-name-misses/README.md),
`field_by_name("__unknown__")` went from two allocations to zero.
The Channelz case fell from 1,032 to 414 instructions per lookup.
Successful lookups had mixed timing results.

Loading Channelz retained **477 KB with pbrs vs. 672 KB with prost-reflect**.
On Google's proto2 and proto3 test schemas, pbrs held 1.43 MB vs. 1.11 MB.
pbrs kept each schema cached after drop and made zero allocator requests
on reload. [Compare first load, drop and reload](evidence/reflection-field-maps/README.md#first-load-drop-and-reload).

Four readers parsing a packed ID on the second warmed type used
203 ns of CPU per read, down from 297 ns. The p99 fell from 451 to
250 ns. prost-reflect 0.16.5 used 243–433 ns of CPU across three
benchmark setups. [Nested reads](evidence/reflection-shared-cache/README.md#four-readers)
used 931 ns with pbrs and 767–1,812 ns with prost-reflect.

With [4,096 one-field types](evidence/reflection-large-pool/README.md),
loading the descriptor set retained **21.7 MB with pbrs and 8.3 MB with
prost-reflect** before any reads. Repeatedly parsing one packed ID from
two active types took 85–95 ns of CPU per message with one pbrs reader
across both builds and CPU layouts. With all types active, that range
was 137–265 ns and the faster library varied.

These comparisons are single-host observations. [Check qualification against
the project targets](scoreboard.md#product-goals).

## Find a workload

| Workload | Recorded results | Run it |
| --- | --- | --- |
| Fresh kernel message and arena, decode and drop | [Six typed scalar fields with pbrs and C upb](evidence/kernel-upb-lifecycle-20261207/README.md) · [Borrowed descriptors, six getters, oneofs and sparse fields](evidence/kernel-upb-lifecycle-20261207/borrowed-fields/README.md) · [Reusing resolved fields](evidence/kernel-upb-lifecycle-20261207/resolved-fields/README.md) · [Map finalization trial and unchanged allocation counts](evidence/kernel-upb-lifecycle-20261207/map-finalization/README.md) · [Strict and partial parsing with required-field controls](evidence/kernel-upb-lifecycle-20261207/required-validation/README.md) | [Direct kernel replay](evidence/kernel-upb-lifecycle-20261207/README.md#replay-locally) |
| Forward a message with packed IDs | [Choose the input and reuse the output](#forward-a-packed-field) · [First writes and forwarding](evidence/packed-borrow-int32-20261214/README.md) · [Read or edit later](evidence/packed-forward-int32-20261214/README.md) · [Mixed widths](evidence/packed-mixed-write-20261214/README.md) · [Short ID batches](evidence/packed-short-read-20261214/README.md) · [Negative IDs](evidence/packed-decode-capacity-20261214/README.md) | `python3 -B docs/evidence/packed-borrow-int32-20261214/borrow.py report lateforward9` |
| Small packed IDs in a large shared input | [When does the parser keep the buffer?](#when-does-a-packed-field-keep-the-input) · [Compare the same wire bytes](evidence/packed-field-group-20261214/README.md) | `python3 -B docs/evidence/packed-field-group-20261214/report.py shareoverread1` |
| First and cached reads of packed IDs | [When does `ids()` allocate?](#when-does-ids-allocate) · [Compare 40 cases with Prost](evidence/packed-one-read-20261214/README.md) | `python3 -B docs/evidence/packed-one-read-20261214/case.py read1` |
| Clone a generated message or release its shared input | [When to clone](#clone-a-message-with-packed-fields) · [Packed int32](evidence/packed-clone-owners-20261214/README.md) · [Packed int64](evidence/packed-lifetime-20261214/README.md) | `python3 -B docs/evidence/packed-clone-owners-20261214/compare_owners.py` |
| Deep clone and drop with Google's generated API | [CPU and requested allocations for Rust, C upb and C++ on five shapes](evidence/kernel-clone-20261207/README.md) | [Rebuild the peers and repeat the comparison](evidence/kernel-clone-20261207/README.md#replay) |
| Message encode, decode and full read | [December 14, 28 fixtures](evidence/readme-20261214/README.md#protobuf-with-owned-output) · [December 7](evidence/codec-candidate-20261207/README.md) · [v0.2.2 comparison](benchmarks/release-v0.2.2.md#owned-message-codecs) | [Codec survey and slower fixtures](benchmarks/running.md#message-codecs) |
| Recursive generated bindings and duplicate message fields | [Shared input and full reads against Prost](evidence/native-self-parse-20261207/README.md) · [Default vs. boxed child storage and Prost](evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md) · [Duplicate singular children and allocations](evidence/native-self-parse-20261207/second-occurrence/README.md) | [Regenerate and measure the consumer](evidence/native-self-parse-20261207/README.md#replay) |
| Repeated fields with runtime descriptors | [Shared types vs. prost-reflect](evidence/reflection-shared-cache/README.md) · [Large pools](evidence/reflection-shared-cache/README.md#large-pools) · [Fixed-width allocations](evidence/reflection-packed-growth/README.md#memory-and-drop) · [Reusable writes](evidence/reflection-bool-write/README.md) | [Replay the read and setup comparisons](evidence/reflection-shared-cache/README.md#reproduce-the-results) |
| Runtime descriptors and reflection | [Pool reuse, reloads and per-operation costs](evidence/reflection-person-20261207/pool-reuse/README.md) · [CPU and allocations against prost-reflect](evidence/reflection-person-20261207/parse-cost/README.md) · [Dense, sparse, unknown and empty messages](evidence/reflection-person-20261207/field-lookup-empty/README.md) | [Reflection replay](evidence/reflection-person-20261207/README.md#replay) |
| Protoc code generation | [Generator CPU and output checks](benchmarks/scaling-20261119.md#generate-source-by-file) | [Codegen benchmarks](benchmarks/running.md#code-generation-and-consumer-builds) |
| Payload sharing and gRPC-Web text | [Copy counts, buffer ownership and encoder timings](zero-copy.md) | [Per-operation copy and sharing counters](../bench/devloop/README.md) |
| Native gRPC client | [Matched clients and servers](evidence/grpc-endpoints-20261214/README.md) · [Queued and live uploads](benchmarks/scaling-20261119.md#fully-queued-client-uploads) | [RPC benchmarks](benchmarks/running.md#grpc-client-and-server) |
| Native gRPC server | [First-reply timing and CPU at matched load](evidence/grpc-first-reply-20261207/README.md) · [Short-stream throughput, both tails and CPU against Tonic](evidence/grpc-writer-availability-20261207/terminal-grant/README.md) · [Request memory and streaming throughput](benchmarks/scaling-20261119.md#native-rpc-storage) | [RPC benchmarks](benchmarks/running.md#grpc-client-and-server) |

Each result applies to its dated source, workload and host. Follow the raw captures
for individual cases and the [benchmark contract](benchmark-contract.md) for
qualification requirements.

## Earlier measurements and methods

- [How close are the kernel, bindings and gRPC endpoints to their targets?](scoreboard.md#product-goals)
- [Replay the December 7 codec survey at 3× Prost](benchmarks/running.md#replay-the-prost-survey)
- [Four-reply server admission, tail latency and CPU at 2,000–32,000 offered RPCs/s](evidence/grpc-four-reply-offered-load-20261207/README.md)
- [Google-generated Rust kernel vs. direct C upb](evidence/kernel-upb-lifecycle-20261207/README.md)
- [Native and Tonic server throughput, tails, CPU and allocations at matched queue depths](evidence/grpc-response-channel-depth-20261207/README.md)
- [Same-connection warmup and measured RPC counts](evidence/grpc-load-warmup-20261207/README.md)
- [First reply vs. stream completion at 500 offered RPCs/s](evidence/grpc-first-reply-20261207/README.md)
- [Short server streams at fixed total response size](evidence/grpc-stream-shapes-20261203/README.md)
- [Matched native and Tonic endpoints with the same Prost codec](evidence/grpc-matched-endpoints-20261203/README.md)
- [Recursive full and root-only reads with pbrs and Prost](evidence/nested-read-20261203/README.md)
- [Native gRPC throughput and latency, November 23](benchmarks/native-data-20261123.md)
- [v0.2.2 codec and RPC results](benchmarks/release-v0.2.2.md)
- [Run benchmarks](benchmarks/running.md) · [Earlier results](benchmarks/grpc-20261024.md)
- [Qualification](scoreboard.md)

On `main` after `v0.2.2`, removing gRPC metadata saves one allocation
per call that parses a header name. Two paired measurements of the isolated
methods took 8.4–10.9% less time for populated custom ASCII and binary keys.
The reserved-key control kept zero allocations in both builds.
[Metadata removal samples](https://github.com/mingley/pure-protobuf/actions/runs/44681649868/artifacts/14604891685)

The November 18 codec survey compares throughput with Prost and upb using
Rust 1.100.0 and the standard allocator. The dev-loop report tracks remaining
allocation costs in codec and RPC cases.
[Codec throughput](benchmarks/codec-throughput-20261118.md) ·
[Hosted allocation comparison](benchmarks/devloop-preparation-20261118.md)

| Component | What to look for | Evidence |
| --- | --- | --- |
| Dynamic protobuf parsing | Inline first table, allocation counts and nested controls | [Record](evidence/dynamic-table-memo-20261118/README.md) |
| Packed boolean encoding | Fresh generated encoding, reallocation counts and second-host replay | [Record](evidence/packed-bool-20261118/README.md) |
| Generator field spellings | Allocation requests and byte-identical generated code | [Record](evidence/field-names-20261118/README.md) |
| Generator field bindings | Removal of the second naming pass, generated storage selectors | [Record](evidence/codegen-message-bindings-20261118/README.md) |
| Protoc plugin responses | CPU and allocations for serializing generated files | [Record](benchmarks/codegen-response-20261118.md) |
| Server method paths | Warmed unary and server-stream allocations and hook controls | [Record](evidence/server-path-20261118/README.md) |
| Timed native clients | Client CPU and allocations on one ready connection | [Record](benchmarks/client-deadlines-20261118.md) |
| Health status | Check, single-service updates and shutdown at 256 services | [Record](benchmarks/health-updates-20261118.md) |
| Server admission | Requested bytes and closed-loop TCP server throughput | [Record](benchmarks/server-admission-20261118.md) |

Earlier transport and codec results remain available for their recorded
revisions. [November 17 follow-up](evidence/safe-hotpaths-20261117/README.md)


## Compare pbrs with tonic and Prost

[Start with the December 14 comparison](#prost-and-tonic-results). The
studies below cover earlier revisions and additional workloads.

Start with the workload closest to yours. These are measurements of the named
revisions on shared hosts, not results for every version or workload. The run
guides show similar tests; each result describes its own exact setup.

| Question | Recorded comparison | Run similar tests |
|---|---|---|
| How many allocations does a unary RPC request? | [Query RPC at `41d94325`](benchmarks/devloop-452-to-41d-20261110.md#selected-allocation-cells): native pbrs used more allocations but fewer requested bytes than tonic/Prost. Both endpoints ran in one process. | [Development loop](benchmarks/running.md#development-loop-comparisons) |
| How much CPU does a unary server use? | [1 KiB unary at `933bf877`](benchmarks/grpc-20261024.md#shipping-build-loss), Linux x86-64: native server CPU was 1.18–1.46× tonic/Prost in four pairs. | [gRPC client and server](benchmarks/running.md#grpc-client-and-server) |
| How many allocations does the codec request? | [Query and EntityList at `713038c7`](benchmarks/devloop-656-to-713-20261110.md#codec-allocations): pbrs used more for the selected Query operations; EntityList results vary. | [Message codecs](benchmarks/running.md#message-codecs) |
| How long does generation take? | [Aligned generation at `5fe70efd`](benchmarks/codegen-aligned-20261110.md), AMD EPYC 9V74: pbrs lean used more CPU in every pair for three synthetic schemas. Generated APIs and output sizes differ. | [Code generation](benchmarks/running.md#code-generation-and-consumer-builds) |

Requested allocation bytes are cumulative requests, not peak live memory.
For broader claims, check the [qualification scoreboard](scoreboard.md) and
the controls and limitations in each record. For smaller component screens,
see [metadata lookup](benchmarks/metadata-lookup-20261110.md) and
[trace-context extraction](benchmarks/traceparent-screen-20261110.md).

## Transport, Web and cancellation

| Read | Scope |
|---|---|
| [TLS portability on x86-64](benchmarks/tls-portability-x86-20261110.md) | Configuration and warmed RPC controls, November 10 |
| [Drop-only cancellation screen](benchmarks/drop-only-cancel-screen-20261110.md) | Unary unpolled-call and endpoint CPU, controls and allocation limits, November 10 |
| [Drop-only construction repeat](benchmarks/drop-only-construction-repeat-20261110.md) | Matched unpolled lifecycle and held-call CPU with controls, November 10 |
| [Receive accounting candidates](benchmarks/recv-budget-rpc-screen-20261110.md) | Unmerged candidates: loopback CPU and layout with a non-default frame budget, November 10 |
| [Small-response budget screens](benchmarks/direct-response-budget-20261110.md) | Shipped reserve and budget: client, native server and cancellation CPU, November 10 |
| [Small-response reserve, native server](benchmarks/response-reserve-native-server.md) | Unmerged repair: native-server CPU and allocation samples, November 10 |
| [Small-response reserve, longer follow-up](benchmarks/response-reserve-screen-long.md) | Historical prototype: longer CPU samples and Miri failure, November 10 |
| [Small-response reserve, revised](benchmarks/response-reserve-screen-revised.md) | Historical prototype: loopback CPU and a later Miri failure, November 10 |
| [Small-response reserve screen](benchmarks/response-reserve-screen.md) | Unmerged prototype: loopback CPU, allocations and functional limits, November 10 |
| [Synthetic Call polling](benchmarks/call-poll-component-screen-20261110.md) | Unmerged prototype: component CPU and controls, November 10 |
| [Streaming Call poll-state screen](benchmarks/streaming-call-poll-screen-20261110.md) | Unmerged prototype; server/bidi `Call` futures end after response headers, November 10 |
| [Streaming sender-failure logging](benchmarks/streaming-sender-failure-20261110.md) | Source-scoped CPU controls and allocation tradeoffs, November 10 |
| [Split streaming observer experiment](benchmarks/streaming-observer-split-20261110.md) | Rejected split futures: fewer requested bytes, slower bidi CPU and a larger fixture, November 10 |
| [Compact streaming sender limits](benchmarks/compact-sender-limits-20261110.md) | Held representation: smaller sender, no measured CPU or allocation gain, November 10 |
| [Unpolled-call cancellation screen](benchmarks/unary-unpolled-drop-screen-20261110.md) | Unmerged prototype: unary lifecycle and endpoint CPU, November 10 |
| [Identity frame staging screen](benchmarks/identity-frame-staging-20261110.md) | Rejected chunk staging, whole-frame timing losses and synthetic backing retention, November 10 |
| [Unary cancellation on 713](benchmarks/unary-cancel-713-screen-20261110.md) | Matched endpoint and unpolled-call CPU, allocations and controls, November 10 |
| [Unary filter state and allocations](benchmarks/unary-filter-layout-20261110.md) | Future and cancellation-flag sizes, warmed and retained-call allocations, November 10 |
| [No-capture unary filter experiment](benchmarks/unary-filter-no-capture-screen-20261110.md) | Unselected early-filter draft: construction, endpoints and controls, November 10 |
| [Rebased unary cancellation screens](benchmarks/rebased-unary-cancel-screen-20261110.md) | Unrefined 1e-based no-logger and excluded-method endpoint results, November 10 |
| [Unary filter refinement screen](benchmarks/unary-filter-refinement-screen-20261110.md) | Unmerged early-filter draft, mixed CPU and higher requested bytes, November 10 |
| [Integrated unary cancellation screen](benchmarks/integrated-unary-cancel-screen-20261109.md) | Unmerged no-logger endpoint draft; mixed CPU results across shared-host screens, November 9 |
| [Unlogged cancellation screen](benchmarks/unlogged-cancel-screen-20261109.md) | Standalone primitive: two unmerged drafts and signal/lifecycle CPU losses, November 9 |
| [gRPC-Web text encoder repeat](benchmarks/web-text-encoder-repeat-20261109.md) | Unmerged variants, allocation gains and aligned CPU losses, November 9 |
| [Buffered gRPC-Web text encoder holdout](benchmarks/web-text-encoder-buffered-20261109.md) | Unmerged candidate gains and short-fragment losses, November 9 |
| [gRPC-Web text encoder screen](benchmarks/web-text-encoder-20261109.md) | Unmerged candidates and CPU controls, November 9 |
| [Status trailer allocations](benchmarks/status-trailers-20261109.md) | Standalone trailer construction, November 9 |
| [Stream-batch capacity diagnostic](benchmarks/stream-batch-capacity-20261108.md) | Historical 16 KiB candidate with paired allocation tradeoffs, November 8 |
| [Balanced authority storage](evidence/balanced-authority-storage-20261106/README.md) | Dev/test layout and constructor allocations for the routing fix; remaining costs included, November 6 |
| [Endpoint origin cost](benchmarks-history.md#endpoint-origin-cost-november-5) | Matched in-memory unary CPU, allocation and layout observations, November 5 |
| [Send-buffer RPC diagnostic](benchmarks-history.md#send-buffer-rpc-diagnostics-november-3) | Selected endpoint CPU comparisons, November 3 |
| [Latest buffer loop](benchmarks-history.md#buffer-chunk-ownership-november-2) | Isolated ownership operations, November 2 |
| [RPC endpoint results](benchmarks-history.md#correctness-and-rejected-candidates-october-28) | Complete earlier transport comparison, October 28 |

## Protobuf and code generation

### Can a field rename change performance?

Yes. The native Rust generator uses some field names to decide what stays
inside the message. In a [dev-loop comparison](evidence/field-names-20261213/README.md),
renaming `packed_fixed32` to `series_fixed32` in a six-field message cut
its inline size from 64 to 24 bytes. Reading the same input then needed
one more allocation, even when the wire contained only a different field.

Keep names meaningful. For a performance-sensitive change, regenerate
both versions, decode the same bytes, read the fields your application
uses and count heap requests as well as time. Include a sparse input.
Keeping numbers and types fixed here preserved the binary encoding.
A rename still changes Rust accessors and descriptors and can affect JSON
and text consumers. See [how placement works](upb.md#layout-specialization).

### Replace or refill a packed field

For a decoded message that receives similar batches, reuse the vector.
Here is a complete refill for a packed `fixed32` field.

```rust
fn refill(msg: &mut pbrs::gencode::TestAllTypesProto3, batch: &[u32]) {
    let mut values = msg.packed_fixed32_mut();
    values.clear();
    values.extend(batch.iter().copied());
}
```

[Refilling 16 or 256 slots](../tests/repeated_storage.rs) after a
256-value batch made no allocation during the refill. To reuse the output
buffer too, see [Forward a packed field](#forward-a-packed-field).

**When should I use the setter?**

- If you own a replacement `Vec<u32>`, pass it to `msg.set_packed_fixed32(batch)`.
  For a borrowed slice, use `msg.set_packed_fixed32(batch.iter().copied())`.
  Both replace an unread field without decoding the old values.
- If you plan to append, a nonempty owned vector can bring spare capacity
  with it. In the [generated setter test](../tests/repeated_storage.rs),
  moving 31 values with room for 32 lets `msg.packed_fixed32_mut().push(31)`
  append after serialization without allocating. Allow space for the
  field itself and the output buffer.
- After a large spike, use the setter with a smaller batch or
  `msg.set_packed_fixed32([])` to discard the old storage. Clearing through
  the mutable view keeps capacity. In a [shrink test](evidence/packed-replace-20261212/README.md#after-a-large-batch),
  refilling 16 values after 1,250,000 kept 5 MB of value storage.
- If your iterator might fail, collect the new batch successfully before
  clearing the field. The [generated setter](../tests/runtime.rs) collects
  before replacing. Clearing then extending changes the original immediately.

**What if the batch is empty?**

For a packed `repeated int32 ids` field, use `msg.set_ids([])` to
clear any old values. You can call it even if you have never set `ids`.
If the generator groups `ids` with other fields in a separate allocation,
an empty assignment leaves that storage unallocated until you need it.
Taking `msg.ids_mut()` can allocate it immediately.

[Regenerate your bindings](guides/first-message.md)
to pick up the change. The [sparse message comparison](evidence/packed-sparse-storage-20261214/README.md)
shows what happens when the next batch contains one or 16 IDs.

Compare [copy, move and refill costs](evidence/packed-collect-20261212/README.md)
with Prost for the same input ownership. Moving skips a value copy.
If you often send the same message, compare [one, two and eight
writes](evidence/packed-fixed-view-20261212/README.md#repeated-writes)
with the kind of output buffer your application uses.

### Append a packed payload

Use `Packed::append_bytes` when you already have the bytes **inside**
a packed field. Leave out the tag and length. Each call needs a complete
run of values. A network chunk can end halfway through a varint.

```rust
fn collect_ids() -> Result<(), pbrs::ParseError> {
    let mut ids = pbrs::rt::PackedU32::new();
    ids.append_bytes(&[1, 2])?;
    ids.append_bytes(&[0xac, 0x02])?; // 300
    assert!(ids.iter().copied().eq([1, 2, 300]));
    Ok(())
}
```

The first varint run is copied for lazy decoding. Later calls decode
straight from the slice and reuse the field’s storage. If you already
own a `Wire` window, pass it to `append_wire`. That keeps the first
run lazy on a new field and reuses the field allocation on later runs.

**When should I reserve space?** If you plan to read every value,
pass the number of values to `ids.reserve(count)` on an empty field.
The first payload will decode immediately. Skip the reservation if
you might only forward the payload.

For a [measured example](evidence/packed-merge-20261213/README.md),
eight two-value `append_wire` calls after `reserve(16)` took two
allocation requests including the reservation. Starting from an empty
field without a reservation took four. To run the example and check
older generated parsers from a checkout, use

```sh
cargo test --locked -p pbrs --doc append_wire
cargo test --locked -p pbrs --test codegen_compat frozen_parsers_merge
```

[Compare the two paths and the cost of sending a batch](evidence/packed-loop-20261212/README.md).

### Parse a small ID before a large batch

**Do I have to put the ID last?** No. Suppose your message has
`repeated int32 ids = 1;` followed by `repeated sfixed32 samples = 2;`.
A two-byte packed payload might hold one ID or two. For example,
the first byte below is the field tag and the second gives the payload
length in bytes.

| Wire bytes in hex | Decoded IDs |
| --- | --- |
| `0a 01 07` | `[7]` |
| `0a 02 ac 02` | `[300]` |
| `0a 02 07 00` | `[7, 0]` |
| `0a 00  0a 02 ac 02` | `[300]` |

**On main, unreleased.** For a borrowed slice, `pbrs` can keep the
first [one-byte](evidence/packed-sparse-input-20261214/README.md)
or [two-byte](evidence/packed-prefix-20261214/README.md) packed run
in the field itself. It validates the bytes immediately and decodes
the values on demand. An empty run before the ID also avoids a copy.
The samples still require storage. Longer ID runs and a later `bytes`
field can still require a copy of the entire input.

Generated parsers that call `append_varint_run` benefit when you update
the runtime. For older code, [regenerate the bindings](guides/first-message.md).
[Compare both field orders with Prost](evidence/packed-prefix-20261214/README.md#replay)
or try the regression tests in a checkout.

```sh
cargo test --locked -p pbrs --test repeated_storage byte_packed_run
```

### When does `ids()` allocate?

For a single packed run of `repeated int32 ids`, the generated Rust
parser checks the bytes and can delay building the list. The first
`message.ids()` can build it, even if you only call `.len()` on the
result. Later reads of the same unmodified field reuse those values.

If you can route the message by a scalar field, check that field before
accessing the IDs. When you do need them, iterate over `message.ids()`
directly. Calling `message.ids().iter().collect::<Vec<_>>()` makes
another owned list.

**Why does a single ID cost more in one schema than another?** In the
[allocation trace](evidence/packed-one-read-20261214/README.md#where-the-344-bytes-go),
the message with only IDs requested 120 bytes through its first read.
The larger message requested 344 bytes for the same ID. It keeps eight
fields together in a separate allocation. To see how much time the two
shapes took with [identical wire bytes](evidence/packed-field-group-20261214/README.md#one-id-two-messages),
run `python3 -B docs/evidence/packed-field-group-20261214/report.py read1`.
The parser and the cost of dropping the message also differ.

Compare a full read with a cached read on the saved data. Try
`read4` or `shareread1` to change the number of IDs or input ownership.

```sh
study=docs/evidence/packed-one-read-20261214
python3 -B "$study/case.py" read1
python3 -B "$study/case.py" cached1
```

### Parse a field sent in several runs

A sender can write the same packed field more than once in a message.
For example, it can write 32 sensor readings at a time. Each group has
its own tag and byte length. Assemble the complete message before calling
`Parse::parse`. The generated accessor returns the readings in wire order.

**Can an empty run clear a list?** No. For `repeated int32 ids = 6;`,
the hex bytes `32 01 07  32 00  32 01 09` contain three packed runs.
The middle run has length zero. The result is `[7, 9]`. To clear a
list in memory, [use `msg.set_ids([])`](#replace-or-refill-a-packed-field).

**On main, unreleased.** The parser checks the length, then skips
allocating a [separate field group](upb.md#layout-specialization) for
an empty run. Inline fields keep their existing behavior. Regenerate
with the same checkout for [your Cargo build](guides/first-message.md)
and runtime, or rebuild the [standalone plugin](guides/codegen.md#installation)
and rerun `protoc`. [Compare the costs](evidence/packed-empty-wire-20261214/README.md)
or run
`cargo test --locked -p pbrs --test repeated_storage empty_packed_runs`.

**How many slots should I reserve?** For `int64`, three payload bytes
can hold two values (`07 80 01` encodes 7 and 128) or three (`01 02 03`
encodes 1, 2 and 3). Sending those two runs produces five values. If
you have the count from your application, use it when
[appending payloads](#append-a-packed-payload). If all you have is the
message, let the generated parser size the buffer.

In the [five-value example](evidence/packed-split-growth-20261213/README.md),
calling `reserve(5)` on an empty `PackedI64` before `append_bytes` reduced
allocation requests from four to two, including setup and the first read.
This is an existing low-level API. [Compare generated reads with Prost](evidence/packed-split-growth-20261213/README.md#generated-reads-against-prost)
or run the example and see the counts on your machine.

```sh
cargo test --locked -p pbrs --doc 'Packed<C>::reserve'
cargo test --locked -p pbrs --test repeated_storage packed_split_growth -- --nocapture
```

For packed `fixed32`, `sfixed32`, `float`, `fixed64`, `sfixed64` and `double`,
the parser keeps the first payload for lazy decoding. When a second
nonempty run arrives, the parser knows how many values fit in both and
can allocate their space together. A later run can grow that buffer.

[Regenerate with the matching runtime](codegen-compatibility.md#troubleshoot-a-missing-runtime-helper)
to use this path. Existing generated files keep their previous parsing
code. To check the eight-run example from a checkout, run

```sh
cargo test --locked -p pbrs --test repeated_storage split_fixed_runs
```

### Choose a packed integer type for signed deltas

For a **new field** that often holds small negative numbers, try
`repeated sint64`. Rust uses `i64` for both `int64` and `sint64`.
The [wire encodings](https://protobuf.dev/programming-guides/encoding/)
differ. Each negative `int64` takes ten bytes. ZigZag encoding keeps
`sint64` values near zero small on either side of zero.

```rust
fn compare_signed_deltas() -> Result<(), pbrs::SerializeError> {
    use pbrs::{Serialize, gencode::TestAllTypesProto3};

    let deltas = [-2, -1, 0, 1, 2];
    let mut plain = TestAllTypesProto3::new();
    plain.set_packed_int64(deltas);
    let mut zigzag = TestAllTypesProto3::new();
    zigzag.set_packed_sint64(deltas);

    // Both fields have a two-byte tag and a one-byte length.
    assert_eq!(plain.serialize()?.len(), 26);
    assert_eq!(zigzag.serialize()?.len(), 8);
    Ok(())
}
```

Check your actual values. Large positive deltas can take more bytes
with ZigZag. On an existing field, changing `int64` to `sint64` would
[change the values old readers see](https://protobuf.dev/programming-guides/proto3/).
Use a new field number for a new encoding.

[Run the example and compare Rust decoders](evidence/packed-ten-byte-20261212/README.md#compatibility).

### Read packed integers from a complete message

A producer can send packed and unpacked values for the same field.
Parse the message once and iterate over the generated accessor. It
returns the values in arrival order, even when other fields intervene.

```rust
fn check_ids() -> Result<(), pbrs::ParseError> {
    use pbrs::{Parse, gencode::TestAllTypesProto3};

    // Field 76 contains a packed pair, an unpacked value and a final pair.
    let input = [0xe2, 4, 2, 1, 2, 0xe0, 4, 3, 0xe2, 4, 2, 4, 5];
    let msg = TestAllTypesProto3::parse(&input)?;
    assert!(msg.packed_int64().iter().eq([1, 2, 3, 4, 5]));
    Ok(())
}
```

**Should I use `parse` or `parse_bytes` for a few IDs?** Start with
the buffer your application already has. If you need to keep a `Bytes`
handle, compare `parse(input.as_ref())` with `parse_bytes(input.clone())`.
The clone lets the parser share storage. It also adds work.

For [one packed ID](evidence/packed-small-storage-20261213/README.md#choosing-an-input),
the slice path used three allocation requests for 160 bytes through the
first read. The shared path used two for 136 bytes. The slice path
took 54–55 ns of CPU and the shared path took 84–85 ns on the two local
runs. Both figures include dropping the message. If you can move the
buffer into `parse_bytes`, measure that separately. To inspect the
requests per stage without rebuilding, run
`python3 -B docs/evidence/packed-small-storage-20261213/check_stages.py`.

If all you need to do is forward a message, you can skip iterating over
the IDs. The parser checks the packed bytes immediately. It can defer
decoding a single run until you read it. When benchmarking an application
that uses the IDs, include that first read. In a
[local comparison with Prost 0.14.4](evidence/packed-first-allocation-20261213/README.md#why-count-the-first-read),
parsing and summing 256 mixed IDs from a slice ran 1.56× as fast as
Prost with a single packed run and 1.26× with eight runs. With just
one one-byte ID, Prost was about three times as fast. Include small
messages in your workload even if the largest batches look promising.

Preserve the order of values from your application when building a
benchmark. In a [generated full-read comparison](evidence/packed-runs-20261213/README.md),
median pbrs process CPU time per message ranged from 763 to 864 ns
on one CPU. Each parse and sum covered the same 256 signed IDs in
943 bytes. Grouping long and short encodings changed the work the
decoder did. Sorting IDs can also change the meaning of a repeated field.

Benchmark a fresh message for each first read. Iterating over the same
message twice measures a cached list on the second pass. For example,
on [256 wide IDs](evidence/packed-wide-payload-20261212/README.md)
the cached sum used 484 simulated instructions. Parsing and summing
the same bytes used 26,819. Include both cases if your application
reads a message more than once.

Regenerate bindings with the matching runtime to reuse storage across
runs. Verify the allocation bound for 16 IDs in eight runs with
`cargo test --locked -p pbrs --test repeated_storage split_varint_runs`.

Compare values when checking interoperability. A nested message can keep its
original split encoding until edited. Re-encoding its fields can combine
the runs into one. A truncated varint must still fail at the end of its
run, even when a valid field follows.

**Why would another reader accept a value that pbrs rejects?** An
`int64` can take ten bytes. Only one bit is left for the tenth byte,
so it must be `00` or `01`. Nine `80` bytes followed by `02` overflow.
Both pbrs and Prost reject that value. In the [same example](evidence/packed-first-allocation-20261213/README.md#the-tenth-byte),
protoc 35.1 and Python upb 7.35.1 return zero. If the ninth byte
ended the integer, `02` starts a new value and is valid. Try both
cases with `cargo test --locked -p pbrs --test runtime short_packed_varints`.

For IDs of different widths, check the [first read and the byte boundaries](evidence/packed-widths-20261213/README.md).
Run `cargo test --locked -p pbrs --test runtime packed_uint64_pairs` to
exercise reads and edits where the next ID crosses a 16-byte window.

If your IDs usually take nine bytes, include a batch with shorter and
longer values too. Two nine-byte IDs cannot fit in a 16-byte window,
but a nine-byte ID and a seven-byte ID can. The
[read latency comparison](evidence/packed-nine-20261213/README.md)
shows how that difference changes the result. Replay the CPU, allocation,
p50 and p99 samples locally without building the benchmark.

```sh
bash docs/evidence/packed-nine-20261213/replay.sh
```

Keep a copy of a representative batch and rotate it by half its length
in the benchmark. That preserves every ID and changes which widths the
decoder sees first. In the [two-order test](evidence/packed-prefix-20261213/README.md),
a proposed optimization helped one order and slowed the other.
Run `bash docs/evidence/packed-prefix-20261213/replay.sh` to see both.

**How many allocations does a short list need?** In the [48-byte example](evidence/packed-getter-20261213/README.md),
the same 12 IDs took four allocation requests with short values first
and five with wide values first. Try any payload length from 40 to
81 bytes. This command reads saved counts for pbrs, a rejected trial
and Prost, including the cost of appending one more ID.

```sh
python3 -B docs/evidence/packed-getter-20261213/sweep.py 48
```

**Can the first read use more memory even if the total looks better?**
Yes. Try three `-1` IDs followed by eight `128` IDs. A test decoder
requested 192 bytes for the decoded vector on first read. The current
decoder requested 120. After two pushes the totals were 192 and 296.
Measure each stage separately. The [packed ID comparison](evidence/packed-mask-20261213/README.md)
includes the inputs, CPU time, latency and a test that catches both
allocation regressions.

**Can I reuse the output vector after a failed decode?** Yes.
When you call `pbrs::rt::VarintI64::decode` directly, a malformed ID
can leave earlier IDs from the same payload in your vector. Use
`let start = out.len()` before the call. If it fails, use `out.truncate(start)`
to discard just those additions. The [runnable example](../src/packed.rs)
shows how to keep the previous values for the next call.

**Can I combine packed payloads before decoding?** Keep their boundaries.
For `int64`, `80 01` is 128 in one payload. If the first payload ends in
`80` and the next starts with `01`, joining the bytes hides an error.
Pass each payload to `decode` separately and reuse the same output
vector. The [two-field example](evidence/packed-caller-20261213/README.md#where-does-one-packed-field-end)
shows what both Rust parsers, protoc and Python upb do at 15, 16 and 17 bytes.

Include this error path when testing buffer reuse. A
[one-time capacity check](evidence/packed-initial-20261213/README.md)
saved a request on 108 of 168 valid input cases. It also allocated
before rejecting a bad first ID and slowed 16 of 44 complete reads.
[Waiting until the first valid ID](evidence/packed-growth-20261213/README.md)
avoided that allocation. It helped the 48- and 49-byte inputs but slowed
the 41- and 45-byte ones. The shipped decoder keeps its growth policy.

To test a change, run
`cargo test --locked -p pbrs --test repeated_storage packed_wide`.
The tests include a fifth ID that overflows after four valid ones.
Check both the decoded prefix and the bytes requested for it.

**What happens on the next edit?** Start with a vector that has room
for five IDs. Decode four wide and seven short IDs, then push one more.
A [trial that batched the last seven](evidence/packed-tail-20261213/README.md)
requested only 88 bytes for the read but 176 more on the next push.
Individual pushes requested 240 bytes in total. The test now checks
both stages across six starting capacities and fifteen tail lengths.
To compare both trials with Prost using saved samples, run
`python3 -B docs/evidence/packed-tail-20261213/compare_tail.py`.

Also split the IDs across several packed fields. A field with fewer
than 16 payload bytes skips bulk decoding, even in a large message.
For example, [16 IDs across eight fields](evidence/packed-suffix-20261213/README.md)
made zero bulk calls. Run `bash docs/evidence/packed-suffix-20261213/replay.sh`
to check which cases exercise the loop and compare time, instructions
and allocation counts without rebuilding.

**Measure the first read together with parsing.** With 16 IDs in one
packed field, the first getter made three allocation requests. Split
the same IDs across eight fields and all five requests happened during
parsing. [See the costs by field](evidence/packed-empty-20261213/README.md)
or check the archived counts locally.

```sh
python3 -B docs/evidence/packed-empty-20261213/compare.py --paths
```

**Does your service read the IDs?** Include the first getter and
drop the message inside the timer. In a [16-ID comparison](evidence/packed-handles-20261213/README.md),
pbrs parsed and dropped one shared field faster than Prost. Reading the
values made Prost faster overall. The first getter made three allocation
requests, while cloning and dropping the shared input made none.
[Replay the comparison](evidence/packed-handles-20261213/README.md#verify-or-rerun)
to see how splitting the field moves work into parsing.

**Should I convert a slice to `Bytes`?** Start with the input you already
have. In a [full read of 16 IDs](evidence/packed-share-20261213/README.md),
`parse_bytes` with a pre-shared buffer saved one allocation, but a borrowed
slice was faster for a single packed field. The first `Bytes` clone can
allocate. Include the same preparation in both measurements.

### When does a packed field keep the input?

A message parsed with `parse_bytes` can share the caller’s buffer.
If you cache the message, a tiny field could keep the whole buffer
alive. The [sharing policy](evidence/packed-share-20261213/README.md#when-does-the-field-copy)
lets the parser copy just that field when the input is large.

For a packed varint payload of one or two bytes, that copy now fits
inside the field’s existing storage. One ID of 300 (`ac 02`) and two
IDs of 7 and 0 (`07 00`) both fit. Count the payload bytes, excluding
the field tag and length. If the parser can share the input, it still
does. Another field can also keep the buffer alive.

**Is the input a slice of a larger buffer?** The parser sees the
length passed to `parse_bytes`. Sharing any window can keep the
original allocation alive. Check [which field keeps the input](evidence/packed-byte-sibling-20261214/README.md#what-stays-alive)
before [selecting shared bytes](guides/bytes.md#should-i-select-this-field).

Compare a first read at 1,024 bytes and 1,025 bytes. The reports
read the recorded results without compiling anything.

```sh
study=docs/evidence/packed-byte-sibling-20261214
python3 -B "$study/study.py" report shareedgeread1
python3 -B "$study/study.py" report shareoverread1
```

Check that the generated parser releases a large frame and replay
the [earlier ownership comparison](evidence/packed-share-20261213/README.md).

```sh
cargo test --locked -p pbrs --test repeated_storage detaching_short_packed_runs
bash docs/evidence/packed-share-20261213/replay.sh
```

[Check nested messages against protoc](evidence/packed-varint-merge-20261212/README.md#nested-messages)
and [compare parsing with reading all the IDs](evidence/packed-varint-merge-20261212/README.md#generated-ids).

### Clone a message with packed fields

If you only need to inspect the IDs, borrow them with `message.ids()`.
Clone the message when you need to edit one copy and keep the other.
The order of those operations affects what gets copied.

- **Clone before reading** if the copy may only be forwarded. A single
  packed run can share the original bytes. Each copy that later reads
  the IDs decodes them independently.
- **Read before cloning** if both copies need the values. The clone
  copies the decoded vector and its first read needs no allocation.
  Editing either copy leaves the other unchanged.

For [one `int64` ID](evidence/packed-lifetime-20261214/README.md#where-the-bytes-go),
reading both messages requested **168 bytes** when cloning first
(104 for the clone and 32 per read). Reading first requested **144
bytes** (32 for the original read, 112 for the clone and zero for its
first read). Both local dev-loop totals exclude parsing the original.
Try `cargo test --locked -p pbrs --test repeated_storage packed_clones_keep`
to check shared input, reads and edits through a generated message.

#### Keep the values without keeping the input

When caching a message parsed with `parse_bytes`, a small packed field
can keep a large input buffer alive. Reading the field before cloning
can still leave both copies holding the buffer. If you own the source
and want to release that field’s reference, take its mutable view
before cloning. The values stay the same.

```rust
use pbrs::gencode::TestAllTypesProto3;

fn cache_copy(source: &mut TestAllTypesProto3) -> TestAllTypesProto3 {
    if !source.packed_int32().is_empty() {
        let _ = source.packed_int32_mut();
    }
    source.clone()
}
```

For `repeated int32 ids` the method is `ids_mut()`. The guard avoids
allocating storage for an absent field. It decodes an unread run.
Taking the mutable view also invalidates cached output, so skip
this step when you only plan to forward the message. Other fields
and earlier clones can still hold the buffer. If you no longer need
the source, move it into the cache to avoid cloning.

[Check which inputs stay live](evidence/packed-clone-owners-20261214/README.md#input-lifetime)
or run `cargo test --locked -p pbrs --test repeated_storage packed_int32_mut`
to try the generated API.

### Forward a packed field

**Do you usually pass messages through unchanged?** Use `serialize()`
when the next consumer needs its own vector. If you can reuse the
previous output, [clear it and call `encode`](#reuse-the-output-vector).
You can update another field without reading or rebuilding the IDs.
Existing generated Rust bindings pick up the change when you update `pbrs`.

**On main, unreleased.** The writer checks an unread packed
`int32` field if the parser kept it in a single byte range of at
most 32 bytes. If the bytes are already canonical, `parse_bytes`
can supply a shared slice directly. For a private range, the first
write saves a copy of just the payload. Both paths skip decoding
the values and work for packed open enums too.

**Count payload bytes.** IDs 1 through 8 followed by `128` need
ten bytes. Change the last value to `-1` and the field needs 18
bytes because a negative `int32` takes ten bytes. Both now fit.
On the [first write with `-1`](evidence/packed-fallback-int32-20261214/README.md),
`serialize()` went from four allocation requests to one.

For the ten-byte example, these are the allocations for writing
the same message twice without reading its IDs.

| Input | First write | Second write |
|---|---|---|
| `parse_bytes` with a shared frame | Output only | Output only |
| `parse` with a borrowed slice | Ten-byte payload copy and output | Output only |

When using `parse_bytes`, a small field in a large frame can still
be [copied into private storage](#keep-the-values-without-keeping-the-input).
Use the input you already have. Copying a slice just to call
`parse_bytes` would add work before serialization.

**Which time matters?** For a pass-through handler, include
parsing in the measurement. Prost decodes IDs during parsing, so
starting the timer after that step excludes part of the work. The
[borrowed-input measurements](evidence/packed-borrow-int32-20261214/README.md)
separate the first write, a repeat write and a complete forward.
On the first write alone, the ten-byte example now requests
22 bytes in two allocations, down from 92 bytes in three.
Prost still led on first write alone. Repeat writes into a fresh
vector also [slowed down for two shared inputs](evidence/packed-repeat-int32-20261214/README.md#why-the-runtime-stayed-the-same).

**What if I read or change the IDs?** Calling `ids()` for the first
time after forwarding can still allocate the decoded values. Taking
`ids_mut()` invalidates the saved encoding. Packed fields split
across runs and values that need normalization also use the regular
writer. The wire type stays the same. Keep `int32` for existing
fields, even if you often send negative numbers.

For a **new field** with small signed values, consider `sint32`.
Sixteen copies of `-1` need only 16 payload bytes with ZigZag,
compared with 160 for `int32`. [Check your own distribution](#choose-a-packed-integer-type-for-signed-deltas)
before choosing.

**Try it on saved data.** The first three commands isolate the
first write with `-1`, then `128` on shared and borrowed input.
The next two include parsing the same IDs ending in `128` from
borrowed and shared input. The last two add a read or an edit
after forwarding. Each report includes
CPU, elapsed time, p50, p99 and allocations.

```sh
study=docs/evidence/packed-borrow-int32-20261214
python3 -B "$study/borrow.py" report sharelastnegfirst9
python3 -B "$study/borrow.py" report sharelatefirst9
python3 -B "$study/borrow.py" report latefirst9
python3 -B "$study/borrow.py" report lateforward9
python3 -B "$study/borrow.py" report sharelateforward9
python3 -B "$study/borrow.py" report sharelatethenread9
python3 -B "$study/borrow.py" report sharelatethenedit9
```

### Reuse the output vector

Once the consumer has finished with the previous bytes, keep the vector
and call `clear()`. It keeps the capacity. `encode` appends to the vector,
so skipping `clear()` would leave the old message at the front.

```rust
fn forward(
    msg: &pbrs::gencode::TestAllTypesProto3,
    out: &mut Vec<u8>,
) -> Result<(), pbrs::SerializeError> {
    use pbrs::Serialize;
    out.clear();
    msg.encode(out)
}
```

A vector can grow. If the next message usually fits, you can skip
calling `serialized_len()` before every write. For a fixed slice,
check the size first. For a vector that often grows, measure whether
reserving space up front helps.

In [six local second-write examples](evidence/packed-repeat-int32-20261214/README.md),
both pbrs and Prost made zero allocation requests with a warm vector.
With nine copies of `127`, clearing and encoding took about two thirds
of the time pbrs took to return a fresh vector. The gain was smaller
for messages that also carried strings, metadata and headers.
Parsing and the first write are outside this measurement.

```sh
python3 -B docs/evidence/packed-repeat-int32-20261214/reuse.py shareshortreuse9
```

**Does a quick size lookup mean the message writes quickly?** A size
cache tells you how much space to provide. The writer still emits
each map entry and calculates its embedded length. In [two complete
messages](evidence/packed-output-cost-20261214/README.md), adding one
string header left the cached lookup unchanged and added 165 instructions
to each checked write. Both libraries used the same output ownership.

To inspect a generated shared message with and without that entry, run
`python3 -B docs/evidence/packed-output-cost-20261214/stages.py sharelatefullreuse9 sharelatefullnomapreuse9`.
For a correctness check after editing a map, [run the boundary test
against Prost](../tests/proof/codec_benchmark/README.md#check-a-map-edit-against-prost).

**How many map entries do you write?** Check the most common count
as well as a large one. In the [generated map comparison](evidence/string-map-output-20261214/README.md),
one candidate used 8.24% fewer instructions for sixteen short headers
and 1.04% more for a single header on the same shared input. It stayed
out of the generator. Run
`python3 -B docs/evidence/string-map-output-20261214/maps.py` to see
the instruction counts, allocation requests and executable code sizes.

**How many messages do you keep alive?** If you write a large batch,
try the same number of writes with different numbers of prepared messages.
Keep the warm-up objects in your count. In a [local comparison with
two 127-byte header values](evidence/string-map-live-20261214/README.md),
the earlier generator led Prost with 8,192 live messages and trailed
with 10,240. Both runs measured 8,192 writes.

In that comparison, checking the next field after a single tag cut
allocation requests per parse from 5,443 to 1,123 bytes. With 10,240
live messages, Prost time divided by pbrs time for the warmed write
rose from 0.73–0.78 to 2.75–2.80. The first command compares with
Prost and the second compares the two pbrs versions.

```sh
python3 -B docs/evidence/string-map-live-20261214/live.py --case sharevalueedgereuse2
python3 -B docs/evidence/string-map-live-20261214/paired.py
```

### Parse a short list of messages next to a large field

**Regenerate your Rust bindings** to pick up this change. If you use
the bundled `google.protobuf.ListValue`, update `pbrs`. No schema or
wire-order change is needed.

Consider a batch with two small child messages and a 4 KiB payload.
In a [generated consumer](evidence/repeated-child-runs-20261214/README.md),
moving the payload after the list used to raise requested bytes from
312 to 49,272 on shared input. The new parser requested 312 in either
order. Prost requested 128. These numbers count allocator requests in
bytes across a parse, including any growth.

For [four children followed by the same payload](evidence/repeated-child-growth-20261214/README.md),
the latest change cuts requests from **49,416 to 1,032 bytes**. Prost
requests 128 bytes. Parsing in pbrs was 5–14% faster than before and
reached 65–69% of Prost's speed in this local comparison.

**The fifth child changes the estimate.** With five children at field 48,
pbrs requested 888 bytes if the payload came first and 49,488 if it came
last. Prost requested 384 in either order. [Capping the reservation for
a final payload](evidence/repeated-child-sibling-20261214/README.md#what-if-the-payload-ends-the-message)
helped that case but slowed parsing five children before the payload
and sixteen after it. With ten after it, the results varied.

Compare ten cases from the repository root. Add `--live` to measure
committed `HEAD` with [one local build](evidence/repeated-child-sibling-20261214/README.md#compare-pbrs-and-prost-locally).

```sh
python3 -B docs/evidence/repeated-child-sibling-20261214/compare.py
```

**Reusing the message?** After appending and merging one child each,
`high_mut().clear()` kept 49,488 bytes for the next batch in pbrs.
Prost's `high.clear()` kept 256. Refilling with two children made no
allocation calls in either library. To give the storage back, use
[`set_high([])`](guides/codegen.md#reuse-or-release-a-list-of-messages).
The [refill comparison](evidence/repeated-child-clear-20261214/README.md)
shows the cost of the next append.

Read the saved measurements without building a benchmark. The first
command checks four children before the payload and eight after it.
The next two check five children and an append followed by a merge
near the trial's 128-entry reservation limit.

```sh
python3 -B docs/evidence/repeated-child-growth-20261214/growth.py --case sharelowdouble4
study=docs/evidence/repeated-child-limit-20261214
python3 -B "$study/report.py" --case sharehighafter5
python3 -B "$study/report.py" --case sharehighafter127
```

### Repeated strings or bytes next to a large payload

Regenerate your Rust bindings to pick up the new reservation behavior.
The parser counts adjacent entries before reserving space. You can
leave the fields in their usual wire order.

In a [local test with two one-byte strings](evidence/repeated-reservation-20261214/README.md)
and a 4 KiB payload on shared input, moving the payload to the end used
to raise requested bytes from 216 to 65,688. The updated generator
requested 216 in both orders. That change also cost about 4% in
parse time for 32 one-byte `bytes` values.

**If your input is already `Bytes`**, pass it to `parse_bytes`. Updating
the runtime lets default one-byte values outlive the input without a
heap allocation per value. This works with existing bindings. A
[follow-up test](evidence/shared-byte-values-20261214/README.md) with
32 of those values followed by a 4 KiB field saw allocation requests
drop from 34 to two. The local parse was 2.21–2.23× as fast as before
and 1.43–1.48× as fast as Prost. With two or four entries, Prost still
won. Two-byte values still required a copy per item.

Run these from the root to inspect the saved dev-loop results.
`after32` puts the large field last. `pair` changes each item from
one byte to two. The summary separates CPU and elapsed time. Each
case report includes allocations and any sampled p50/p99 pairs.

```sh
python3 -B docs/evidence/repeated-reservation-20261214/measure.py --case sharestringafter32
study=docs/evidence/shared-byte-values-20261214
python3 -B "$study/bytes.py" --summary
python3 -B "$study/bytes.py" --case sharebytesafter32
python3 -B "$study/bytes.py" --case sharebytespairafter32
```

#### Choose storage for repeated byte values

**If you already receive `Bytes` and finish with the whole message at
once**, try selecting the repeated field in your build script. For a
field named `chunks` on `cases.Batch`, add
`.bytes([".cases.Batch.chunks"])` to `pbrs::codegen::Config::new()`
before `compile_protos`. Regenerate the bindings and pass the input to
`Batch::parse_bytes`. The selected field now has a `chunks_shared(index)`
getter. [Selection rules and API differences](../tests/proof/codegen_parity/bytes.md)
include map fields and oneofs.

**If you keep one small value for a long time**, consider the default
or copy that value before dropping the message. In a local
[dev-loop comparison](evidence/detached-byte-runs-20261214/README.md)
of 32 two-byte values followed by a 4 KiB field, the selection parsed
2.18–2.25× as fast as Prost on shared input. Keeping one value retained
the input. Replacing that last value freed 4,304 bytes, versus two
with the default. With four values, parse speed was close to Prost.

**For `parse(&slice)`**, measure your workload separately. In the
32-item case the selection made 35 allocation requests versus three
by default, yet parsed 1.30–1.33× as fast. These commands compare
the existing option with default pbrs and Prost.

```sh
study=docs/evidence/detached-byte-runs-20261214
python3 -B "$study/runs.py" --selected --summary
python3 -B "$study/runs.py" --selected --case slicebytespairafter32
```

### Forward fixed-width numbers

On little-endian targets, regenerated bindings can size and write the
six packed fixed-width types above directly from the parsed bytes or
the current values, including after an edit. The output still needs room
for the message. Other fields can have their own allocation costs.

In the [5 MB example](evidence/packed-fixed-view-20261212/README.md),
this saved a second 5 MB buffer when forwarding two runs as one. If
you keep older generated files or run on a big-endian target, sizing
decoded values can still build that buffer. Packed varints use a separate
encoding path.

### Check a packed batch against a byte limit

If you already have a batch of `fixed32` values, each word needs four
payload bytes. For an uncompressed protobuf message limit in bytes, you
can reject a batch when `words.len() > limit / 4` before setting the field.
Division avoids overflow. Passing that check only means the payload fits.
Check `msg.serialized_len()` on the complete message for the tag, length
prefix and other fields.

When the limit applies to the complete message, check the size before
reserving space. For throughput estimates, include preparation and the
number of writes you actually make per batch.

### Update or discard packed values

If you already inspect a field,
skip the mutable view when the value matches. For example, to replace
the first word only when it exists and has changed, use the generated
accessors on `TestAllTypesProto3`.

```rust
fn update_first(msg: &mut pbrs::gencode::TestAllTypesProto3, next: u32) {
    if msg.packed_fixed32().get(0).is_some_and(|old| old != next) {
        msg.packed_fixed32_mut().set(0, next);
    }
}
```

If you only need to forward a message, encode it directly. Reading an
untouched field can decode it. The [earlier edit comparison](evidence/packed-edits-20261212/README.md#application-example)
measured an extra 16 KiB allocation for 4,096 previously read values.
[Regenerated bindings](#forward-a-packed-field) avoid that copy on
little-endian targets even when you do change a value.

**Dropping an unread packed field?** On a parsed message with 4,096
`int32` values, `message.set_packed_int32([])` discarded them without
allocating. `message.packed_int32_mut().clear()` decoded the list first
and kept its capacity, which saved allocations on refill. If you already
know the field is absent, skip both calls. [Compare discard, refill and
the next write](evidence/packed-sibling-20261212/README.md).

### Codec measurements

| Read | Scope |
|---|---|
| [Ten-byte integers](evidence/packed-ten-byte-20261212/README.md) | Compare negative IDs, short reads and mixed runs with Prost. [See how ZigZag affects message size.](#choose-a-packed-integer-type-for-signed-deltas) |
| [Packed integer validation and storage](evidence/packed-validate-20261212/README.md) | Reproduce parse, first read and append measurements, with 47 cases and the remaining losses against Prost, December 12 |
| [Packed integer runs](evidence/packed-varint-merge-20261212/README.md) | Check one, two and eight runs, interleaved unpacked values and single-run controls against Prost, December 12 |
| [Forwarding packed fixed-width fields](evidence/packed-fixed-view-20261212/README.md) | Compare split messages and repeated sends with Prost, including the 5 MB case and losses on small integers, December 12 |
| [Packed fixed32 edits](evidence/packed-edits-20261212/README.md) | Compare sizing, allocation and write costs for edits, unchanged repeats and large fields, December 12 |
| [Generated field order and edits](evidence/writer-prefix-20261212/README.md) | Reproduce a `oneof` byte difference with Prost, then compare 28 writes with and without a shared prefix, December 12 |
| [Packed fields and generated size](evidence/packed-fallback-20261212/README.md) | Compare 20 public writes, two smaller generators and a fresh consumer on five runtime versions, December 12 |
| [Codegen target-file cache](benchmarks/codegen-target-cache-20261110.md) | Held match-reuse experiment: grouped and interleaved holdouts, November 10 |
| [Reading non-minimal protobuf field tags](evidence/bounded-tags-20261212/README.md) | Compare seven parser paths, check the five-byte limit and separate faster key reads from mixed whole-message results, December 12 |
| [Packed and unpacked integers in the same field](evidence/packed-unpacked-20261212/README.md) | Compare two allocation experiments with Prost and replay 24 generated cases, December 12 |
| [Merging split packed fields](evidence/packed-segments-20261212/README.md) | Check generated reads and mutation against Prost in one, two and eight runs, reproduce a custom codec failure and compare two held allocation experiments, December 12 |
| [Packed integer reads and appends](evidence/packed-reserve-20261211/README.md) | Compare allocations and CPU for medium lists, reproduce the 17-ID append regression and check the larger controls, December 11 |
| [Reading two packed integers per window](evidence/packed-pairs-20261211/README.md) | See which widths benefit, compare 48 pairs with Prost and reproduce the separate negative-ID and size checks, December 11 |
| [Full reads of wide packed integers](evidence/packed-wide-reads-20261211/README.md) | Compare cold and cached reads with Prost, replay six held trials and check short-input regressions, December 11 |
| [Validating and reading packed integers](evidence/packed-boundaries-20261211/README.md) | Compare 14 parse/drop cases and 14 full reads with Prost. Includes separate five- through nine-byte measurements, December 11 |
| [Reading packed integers against Prost](evidence/packed-decode-20261211/README.md) | Parse and sum every value. Includes 11 inputs, allocation counts, profiles and offline replay for the decoder change, December 11 |
| [Packed integers against Prost](evidence/packed-construction-20261211/README.md) | Faster mixed and negative integer validation. Includes full-read losses, held setter changes and an offline replay, December 11 |
| [Generated packed setter and parse controls](evidence/packed-setter-layout-20261207/README.md) | The 16-ID setter improved across builds. Parse/drop varied with the consumer binary, December 7 |
| [Compact descriptor literals](benchmarks/compact-descriptor-literals-20261110.md) | Held reflective-output experiment with lean CPU concerns, November 10 |
| [Lean codegen instruction profile](benchmarks/codegen-instruction-profile-20261110.md) | Callgrind caller edges and native controls for 5fe, November 10 |
| [Aligned codegen settings](benchmarks/codegen-aligned-20261110.md) | Descriptor-matched generation CPU, output partition and controls, November 10 |
| [Lazy-message cell seeding](benchmarks/lazy-cell-seeding-20261110.md) | Held Query CPU experiment across Rust 1.85 and 1.99, November 10 |
| [Codegen filename memo](benchmarks/codegen-file-memo-20261110.md) | Held codegen allocation experiment with CPU holdouts, November 10 |
| [Codegen reservation experiment](benchmarks/codegen-reservation-20261110.md) | Rejected per-target estimates: output hashes and CPU holdouts, November 10 |
| [Repeated storage screens](benchmarks/repeated-singleton-20261110.md) | Unmerged singleton and Query-only diagnostics: allocation size tradeoffs and shifting CPU controls, November 10 |
| [Consuming shared byte buffers](benchmarks/bytes-ownership-consume-20261110.md) | Conversion allocations and retained capacity, November 10 |
| [Inline packed-cache experiment](benchmarks/inline-packed-cache-20261110.md) | Rejected candidates: fresh allocation savings and warm CPU losses, November 10 |
| [Query field placement](benchmarks/query-field-placement-20261109.md) | Unmerged Query layout, allocation gains, larger objects and mixed CPU, November 9 |
| [Query and mixed-byte allocations](evidence/query-mixed-allocations-20261109.md) | Component allocation counts, November 9 |
| [Entity allocation sites](evidence/entity-allocation-sites-20261109.md) | Instrumented construction, assignment and packed-cache scopes, November 9 |
| [Packed setter experiment](benchmarks/packed-setter-20261109.md) | Rejected setter candidate and measured losses, November 9 |
| [Rejected medium-string validator](evidence/rejected-medium-core-utf8-20261106/README.md) | An 80-byte name gain with Unicode and boundary losses; all 756 CPU processes, November 6 |
| [Rejected packed readiness routing](evidence/rejected-packed-readiness-routing-20261106/README.md) | Fresh gains with a remaining large encode-then-getter loss; all 432 processes, November 6 |
| [Rejected cache-first packed encoding](evidence/rejected-packed-cache-first-20261106/README.md) | A local fresh TAT win against pinned Prost with large getter and owned regressions, November 6 |
| [Rejected fused packed encoding](evidence/rejected-packed-fused-20261106/README.md) | Fresh and noncanonical gains with cached and getter regressions; all 432 processes, November 6 |
| [Rejected packed-wire cache](evidence/rejected-packed-wire-cache-20261106/README.md) | Fresh-encode gains with cached and noncanonical regressions; all 432 processes, November 6 |
| [Fresh-encode warmup repair](evidence/fresh-encode-warmup-20261106/README.md) | Separate warmup objects and retain the previously hidden cold-allocation cost, November 6 |
| [Map removal](benchmarks-history.md#map-removal-november-6) | Correctness repair, indexed update gains and small-map costs, November 6 |
| [Rejected borrowed queries](evidence/rejected-query-capability-20261106/README.md) | Lookup allocation gains with a repeatable small-map loss, November 6 |
| [Numbered name allocation](benchmarks-history.md#numbered-name-allocation-november-5) | Repeated-prefix generation and ordinary controls, November 5 |
| [Safe generated defaults](benchmarks-history.md#safe-generated-defaults-november-5) | Opt-in construction, encoding, parse and build costs, November 5 |
| [Earlier generation cost](benchmarks-history.md#generation-cost-november-5) | Matched generator wall time after naming repairs, November 5 |
| [Map equality](benchmarks-history.md#map-equality-november-5) | Warm and cold map comparison CPU and allocations, November 5 |
| [Owned byte buffers](evidence/byte-ownership-20261105/README.md) | Conversion allocations and capacity retention, November 5 |
| [Recursive validation](benchmarks-history.md#recursive-validation-november-4) | Selected protobuf parse and read CPU, November 3–4 |
| [Borrowed-map lookup experiment](evidence/rejected-map-lookups-20261103/README.md) | Rejected lookup candidates, November 3 |
| [Rejected candidates](evidence/rejected-runtime-candidates-20261030/README.md) | Unselected repeated-field and map experiments |
| [Earlier codec and codegen](benchmarks-history.md#codec-and-codegen-comparisons) | Earlier comparisons and their recorded sources |

## Comparisons and methods

| Read | Scope |
|---|---|
| [Dev-loop: c8dd to 0685](benchmarks/devloop-0685-20261110.md) | Advisory proxy rows and tonic/reference allocation controls, November 10 |
| [Dev-loop: 452 to 41d](benchmarks/devloop-452-to-41d-20261110.md) | 1,634 common cells, advisory proxy results and selected allocations, November 10 |
| [Dev-loop: b245 to 09d8](benchmarks/devloop-b245-to-09d8-20261110.md) | 1,634 common cells, advisory budget overruns and selected allocations, November 10 |
| [Dev-loop: 656 to 713](benchmarks/devloop-656-to-713-20261110.md) | 1,634 common cells; advisory exit, proxy limits and selected allocations, November 10 |
| [Dev-loop allocation comparison](benchmarks/devloop-001d-to-1e-20261110.md) | 1,634 common cells; advisory comparison failed and selected allocation results, November 10 |
| [1,634-cell hosted run](https://github.com/mingley/pure-protobuf/actions/runs/42685722680) | `4a2d8e26`; advisory comparison exited 1 and instruction counts were unavailable, November 9 |
| [November 6 hosted comparison](evidence/hosted-devloop-10d94697-20261106/README.md) | All 1,634 cells at `10d94697`, with selected wins, remaining Prost losses and instrumentation limits |
| [Earlier full hosted comparison](evidence/hosted-devloop-20261106/README.md) | All 1,634 cells and repaired fresh lifecycle at `05a3cca5`, November 6 |
| [Codec and generator campaign](evidence/runtime-and-codegen-20261029/README.md) | Combined measurements and remaining losses, October 29 |
| [Benchmark input checks](benchmarks-history.md#benchmark-input-checks-november-2) | Canonical input identity and qualification |

## Older direct links

These links preserve previous section URLs. The [historical results](benchmarks-history.md)
keep the complete tables and their original context.

## Map removal, November 6

[Read this historical result](benchmarks-history.md#map-removal-november-6).

## Numbered name allocation, November 5

[Read this historical result](benchmarks-history.md#numbered-name-allocation-november-5).

## Safe generated defaults, November 5

[Read this historical result](benchmarks-history.md#safe-generated-defaults-november-5).

## Endpoint origin cost, November 5

[Read this historical result](benchmarks-history.md#endpoint-origin-cost-november-5).

## Map equality, November 5

[Read this historical result](benchmarks-history.md#map-equality-november-5).

## Generation cost, November 5

[Read this historical result](benchmarks-history.md#generation-cost-november-5).

## Recursive validation, November 4

[Read this historical result](benchmarks-history.md#recursive-validation-november-4).

## Send-buffer RPC diagnostics, November 3

[Read this historical result](benchmarks-history.md#send-buffer-rpc-diagnostics-november-3).

## Buffer chunk ownership, November 2

[Read this historical result](benchmarks-history.md#buffer-chunk-ownership-november-2).

## Benchmark input checks, November 2

[Read this historical result](benchmarks-history.md#benchmark-input-checks-november-2).

## Rejected runtime candidates, October 30

[Read this historical result](benchmarks-history.md#rejected-runtime-candidates-october-30).

## Correctness and rejected candidates, October 28

[Read this historical result](benchmarks-history.md#correctness-and-rejected-candidates-october-28).

## Latest runtime and generator results, October 27

[Read this historical result](benchmarks-history.md#latest-runtime-and-generator-results-october-27).

## Typed map iteration, October 27

[Read this historical result](benchmarks-history.md#typed-map-iteration-october-27).

## Default transport costs, October 27

[Read this historical result](benchmarks-history.md#default-transport-costs-october-27).

## Server scheduling and nested messages, October 27

[Read this historical result](benchmarks-history.md#server-scheduling-and-nested-messages-october-27).

## Integrated changes, October 27

[Read this historical result](benchmarks-history.md#integrated-changes-october-27).

## Compressed streams, October 26

[Read this historical result](benchmarks-history.md#compressed-streams-october-26).

### Allocation bytes

[Read this historical result](benchmarks-history.md#allocation-bytes).

### CPU

[Read this historical result](benchmarks-history.md#cpu).

## Codec and codegen comparisons

[Read this historical result](benchmarks-history.md#codec-and-codegen-comparisons).

