# Performance qualification

No category has completed the controlled comparisons required by the
[benchmark contract](benchmark-contract.md). Local measurements show useful
improvements and remaining losses; they do not establish an overall ranking.
The [direct parity audit](parity.md) includes reproducible counterexamples and
an earlier deep-read loss. For later measurements and their source revisions,
see the [benchmark results](benchmarks.md).

Start with [performance at a glance](benchmarks/README.md) for the results and
[benchmark commands](benchmarks/running.md) to reproduce them. The
[earlier qualification notes](benchmarks/qualification-history.md) retain
historical campaigns and their original source pins. Interrupted resource
campaigns are not current running jobs or completed soaks.

The [category register](../bench/scoreboard/categories.json) defines the 52
measurement categories, comparators and corpora. In the table below,
`unmeasured` means no qualified comparative result, even where a local
diagnostic exists. The table is a manual index, not a certification of the
latest commit or CI run.

## Product goals

Every workload must meet its own target. The [measurement tables](benchmarks/README.md)
separate the 1.5× minimum from the 2× and 3× stretch goals.
Each target is open. The [benchmark contract](benchmark-contract.md#product-performance-targets)
requires matched operations and workloads. A broad ranking also needs an independent host.

| Target | Measured example | Remaining qualification |
| --- | --- | --- |
| Pure-Rust wire kernel ≥1.5× C upb and ≥1.5× generated C++ | A dense late-field parse took 283 ns in Rust, 126 ns in C/upb and 139 ns in C++. | C++ decode allocations, generated extension handling and the per-operation CPU target. [Kernel results](#wire-kernel) |
| Generated bindings ≥1.5× Prost | On `754d694`, pbrs won 70 of 140 comparisons in all three processes and reached 1.5× in 33, 2× in 12 and 3× in seven. Prost won 60 and 10 varied. | Owned decode, full reads, map ownership, reflection and duplicate children still have losses. [Bindings results](#generated-bindings-and-reflection) |
| Each gRPC endpoint ≥1.5× Tonic's successful throughput and at most two thirds of its p50 and p99 latency | On `a1ee165` native unary throughput reached 1.20× for the client and 1.36× for the server in paired plaintext runs. Neither endpoint met the throughput target in any single swap. | Compare sustained throughput at the same p99 and error budget and latency at equal offered load on independent hosts. [Transport results](#grpc-client-and-server) |

### Wire kernel

[December 16 packed parse and write results](benchmarks/README.md#google-wire-kernel)
compare Rust with C upb 35.1. [The measured decoder](evidence/kernel-empty-bytes/README.md)
cleared 2× in 71 of 72 boolean pairs and 47 of 48 pairs for 1,024
empty byte strings. The 120-integer case reached 1.30×. C led on
fixed widths, mixed numeric messages and all nonempty byte strings.

- Reusing descriptor lookups for eight occurrences of field 64 in a 68-field
  message cut Rust parse/read/drop time from 502 to 283 ns. A sparse control
  slowed up to 3.8% on one link. Borrowing descriptors improved six-scalar
  parse/drop by 1.063× and 1.069×. Empty input favored the previous Rust version.
  Google C/upb used 54% of Rust CPU on parse/drop in the repeat. C++ used 40%
  on parse, six typed reads and drop. None of five clone cases met the target
  against either Google kernel in both captures.
  [Dense and sparse](evidence/kernel-upb-lifecycle-20261207/dense-prefix/README.md) ·
  [Borrowed descriptors](evidence/kernel-upb-lifecycle-20261207/borrowed-fields/README.md) ·
  [Typed reads](evidence/kernel-upb-lifecycle-20261207/resolved-fields/README.md) ·
  [Decode/drop](evidence/kernel-upb-lifecycle-20261207/first-message/README.md) ·
  [Clone CPU and allocations](evidence/kernel-clone-20261207/README.md)
- On a 23-byte six-field message, strict and partial parsing each requested four
  allocations totaling 310 bytes. With six getters, strict parsing took 1.023×
  and 1.011× the CPU of partial parsing. At reuse group size 16, C/upb used
  about 65% of Rust CPU. Caching the six-byte presence buffer saved one warm
  allocation and slowed empty and mixed-schema requests in both captures.
  Inline storage for one unknown saved one allocation and slowed the wide-oneof
  control about 9% on the ordinary minimal-feature link.
  [Required checks](evidence/kernel-upb-lifecycle-20261207/required-validation/README.md) ·
  [Message reuse](evidence/kernel-upb-lifecycle-20261207/message-reuse/README.md) ·
  [Presence reuse](evidence/kernel-upb-lifecycle-20261207/presence-reuse/README.md) ·
  [Unknown-field trial](evidence/kernel-upb-lifecycle-20261207/unknown-first/README.md)
- The `6cccf5a` native archive passed all 6,540 v35.1 cases through Edition
  2023. The separate official generated Rust testee matched the recorded
  Rust/upb responses, including 3,705 skips and one recommended UTF-8 extension
  failure. The corrected kernel matched Google on eight generated-message copy
  controls, including five where the earlier kernel lost subsequent writes.
  [Exact archive results](evidence/kernel-google-conformance-20261207/candidate-6cccf5a.json) ·
  [Generated-message copy controls](evidence/kernel-default-view-copy-20261207/README.md) ·
  [Conformance and skips](evidence/kernel-google-conformance-20261207/README.md) ·
  [Generated extension registry](evidence/kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133)

### Generated bindings and reflection

On December 14 at `754d694`, the [28-fixture survey](evidence/readme-20261214/README.md#protobuf-with-owned-output)
found 70 of 140 comparisons consistently faster with pbrs and 60 with Prost.
Ten varied. Seven reached 3× in all three processes, including the full read
of 256 packed IDs. Construction favored Prost on 23 of 28 fixtures.

The December 7 survey at `9b3b337` timed 28 fixtures in three processes on
one shared host. Each cell compares Prost's median time with pbrs's for the
same operation. A fixture qualifies here only if it reached 3× in every
process. The survey includes both generated and handwritten controls.
[Replay at 3×](benchmarks/running.md#replay-the-prost-survey) ·
[Original samples and build](evidence/codec-candidate-20261207/README.md)

| Operation | Fixtures reaching 3× in all three processes | Prost faster in all three |
| --- | --- | ---: |
| First encode after parse | `nest_d8`, `packed_256` | 8 |
| Repeated encode | `packed_16`, `packed_256` | 11 |
| Owned decode | `packed_256` | 8 |
| Decode and read every field | None | 12 |
| Fresh construction | `rpc_sparse` | 24 |

For example, `packed_16` reached 3.09–4.21× Prost on repeated encode and
0.127–0.136× on fresh construction. The four-level nested full read
reached 0.270–0.331×. These timings isolate binding workloads on that host.

- On `c0daf5a`, decoding a four-level message, reading every value and
  dropping it took 194.11 ns of CPU with default pbrs, 63.35 ns with owned
  children and 58.73 ns with Prost. The first walk alone requested 176 bytes
  by default. A repeated walk requested none. Default pbrs won the shared
  forward in all six blocks at 1.046–1.097× Prost. No inclusive operation
  in this probe reached 3×.
  [First reads, repeated reads and allocations](evidence/codec-first-read-20261212/README.md)
- On `47412e7`, a full read of the depth-eight recursive query used
  79 allocation requests by default, 69 with owned children and 39 in Prost.
  Owned pbrs reached 0.823–0.996× Prost for this read and 1.019–1.104×
  on 100 entities with `Any` payloads. The default beat owned on decoding
  those entities without access in all 12 paired blocks.
  [CPU, allocation callers and instructions](evidence/adoption-child-cost-20261212/README.md)
- On `a26e278`, appending 64 integers to a fresh generated message took
  36.54 ns of CPU and two allocations, down from 156.38 ns and six.
  Prost took 21.84 ns and one. Parsing an existing message, appending 64
  and encoding it reached 1.028–1.084× Prost across six paired blocks.
  [Repeated-field append controls and replay](evidence/repeated-extend-20261212/README.md)
- On `6b96ce6`, replacing a generated repeated field with 64 IDs took
  43.89 ns of CPU and two allocation requests, down from 201.46 ns and
  six. Prost took 24.48 ns and one. With warm vectors both made zero
  requests and Prost still led (7.53 vs 13.71 ns). Copying 64 short
  strings reached 2.385–2.756× Prost but requested more bytes.
  [Copy, reuse and round-trip results](evidence/repeated-copy-20261212/README.md)
- On `cbad872`, copying 256 IDs into a reused vector took 23.23 ns of
  CPU, down from 40.64 ns. Prost took 22.35 ns. The longer pbrs-only
  repeat improved on all populated sizes, while a fresh empty copy lost
  21 of 24 pairs on three CPUs. The 64-ID round trip was flat.
  [Scalar copy results and losses](evidence/repeated-scalar-copy-20261212/README.md)
- On `d35d19a`, editing one of 64 signed IDs took 5.44 ns of CPU,
  down from 6.70 ns. Prost took 1.10 ns. The edit improved in all 24
  longer pairs on three CPUs. Replacing all 64 IDs was flat. Encoding
  after the edit still required seven allocations against one for Prost.
  [Packed edits, cached output and controls](evidence/packed-mutation-20261212/README.md)
- On `4372451`, editing and serializing 64 mixed IDs fell from seven
  allocation requests to three. Prost used one. Median paired Prost
  CPU time divided by pbrs time was 1.012× for 64 mixed IDs and
  1.269× for 256. With 256 two-byte values it reached 3× in 17 of 18
  longer pairs. With 256 negatives Prost won all 18.
  [Input distributions and replays](evidence/packed-output-20261212/README.md)
- On `c905720`, an edit and serialization of 256 negative IDs fell
  from 2,178 to 1,005 ns of CPU. The median paired advantage over
  Prost was 1.904× for negative IDs and 2.023× for mixed IDs. The
  eight-, nine- and ten-byte batches beat the previous build in
  18/18 pairs each. Single wide integers cost 0.53–0.75 ns more.
  Prost led all ten scalar widths by median CPU time.
  [Results by width and remaining gaps](evidence/long-varint-20261212/README.md)
- On `4d66e74`, changing one ten-byte ID then encoding into a reused
  vector took 10.73 ns against 8.59 ns for Prost. A sizing trial cut
  this to 9.69 ns, but owned output rose from 22.27 to 23.03 ns.
  The runtime stayed unchanged. At three bytes, the reused-vector
  gap grew to 16.72 ns against 5.54 ns for Prost.
  [Scalar stages and ownership](evidence/scalar-encode-20261212/README.md)
- On `60816a5`, editing and serializing 256 packed IDs took 943 ns
  for three-byte values and 961 ns for four bytes, down from 1,923
  and 1,936 ns. The median paired advantage over Prost was 1.040×
  and 1.104×. Only one- and two-byte fixed batches reached 3× in
  every pair. For one edited three-byte ID, reused output fell from
  16.65 to 9.52 ns and owned output rose from 22.25 to 22.76 ns.
  [Results, sizing losses and placement control](evidence/varint-writes-20261212/README.md)
- On `f5cf118`, editing and sizing a ten-byte ID took 1.24 ns of CPU,
  down from 5.32 ns against 1.11 ns for Prost. Across changing widths
  owned output rose from 22.65 to 23.42 ns against 17.18 ns. No edited
  scalar reached 3× Prost. Only the one- and two-byte fixed packed
  batches met that target in all 18 pairs among edited cases.
  [Size, output and placement checks](evidence/varint-size-20261212/README.md)
- On `a59117c`, three-byte edited IDs took 22.91 ns with owned output
  against 11.44 ns for Prost. An unshipped trial reduced instructions
  from 259 to 252 but raised mixed-width owned CPU from 23.38 to
  24.60 ns. It helped with 32 unknown varints and slowed sizing with one.
  [Forwarding unknown fields and testing the tradeoff](evidence/unknown-encode-20261212/README.md)
- On `703fb91` an edited three-byte ID took 23.34 ns with owned
  output vs 11.42 for Prost. Neither inline hint passed the short
  unchanged-write checks. Forced inlining saved 18 instructions but
  lost 37/48 three-byte owned pairs in a standalone application.
  [Writer profiles, protoc checks and replay](evidence/inline-writer-20261212/README.md)
- On `de99bd4` the standalone mixed-width edit took 22.91 ns of CPU
  for owned output against Prost's 17.41 ns. Reusing the buffer took
  10.45 vs 11.82 ns, winning 18/18 pairs. No case met 3×. Two private
  changes to fresh-vector serialization failed the instruction checks.
  [Ownership choices, generated API example and profiles](evidence/owned-writer-20261212/README.md)
- On `f041d1b`, returning an edited three-byte integer used 266 instructions
  against 193 for Prost. Of the 73 extra instructions, 28 went to the
  writer and 16 to a separate call frame. Both implementations allocated
  four bytes once. Building the result first saved no instructions.
  [Two consumers, annotated assembly and replay](evidence/owned-instructions-20261212/README.md)
- On `26b6e68`, moving the unknown-field size loop out of line reduced
  the three-byte edit to 260 instructions. Mixed-width fresh output
  slowed from 22.39 to 22.91 ns of CPU, against 17.09 ns for Prost.
  Neither sizing change shipped. On `b39842e`, separating group recursion
  also left 32 calls for 32 ordinary fields and slowed sizing four nested
  pairs from 36.42 to 43.88 ns.
  [Forward with a reusable buffer and replay the comparisons](evidence/unknown-size-20261212/README.md)
- At `fe801e9`, 16 of 40 large packed fixed32 cases reached 3× on
  CPU and elapsed time in every local pair. All eight construction
  plus write cases used more median CPU than Prost. Writing 5 MB
  into reused output first allocated a 5 MB cache on a newly built
  message. The next write allocated nothing. Changing glibc settings
  reversed the first-write result with the same allocation counts.
  [Reuse a buffer and compare first and repeated writes](evidence/packed-fixed-20261212/README.md)
- Two trials on `ccee1f6` saved one payload allocation on the first
  write of built fixed-width values. Reused 5 MB output took about
  one eighth the CPU time after the setter. Each trial exceeded the
  1% instruction limit in 10 of 20 small controls. Neither shipped.
  [First writes, small regressions and conformance](evidence/packed-direct-20261212/README.md)
- On `ab13d39`, 6/16 small packed cases reached 3× Prost on CPU
  and elapsed time in all ten local pairs. Editing a mixed message
  before writing gave 0.78× on reused output and 0.75× on owned
  output by median paired CPU. Guard plus Direct saved one allocation
  per edit and cleared the 20 instruction controls. It lost all 18
  longer CPU pairs on two `int64` values in reused output. No runtime
  change shipped.
  [Clear and reuse fields, compare edits and replay the controls](evidence/packed-empty-20261212/README.md)
- On `b002d16`, editing one of 16 `fixed32` values and writing the same 67
  bytes into reused output took 83.60 ns CPU with an absent sibling
  and 205.41 ns after clearing it. Prost took 131.02 and 130.16 ns.
  A narrower guard helped unchanged fields but lost all 16 longer
  owned mixed edits. The runtime stayed unchanged.
  [Compare sibling storage, sizing, writing and refill costs](evidence/packed-sibling-20261212/README.md)
- In the `d674ff7` dev-loop run, 5/20 writes reached 3× Prost on CPU and elapsed
  time in all 12 rounds. Removing fallback loops reduced generated
  source by 96,414 bytes and cut edited writes with a cleared sibling
  from 208.34 to 194.42 ns CPU on reused output. Owned writes of 16
  fixed32 values slowed in 16/16 longer pairs. Both trials stayed out.
  [Compare packed writes, compatibility and generated size](evidence/packed-fallback-20261212/README.md)
- The `25ddd4a` dev-loop comparison added eight populated cases.
  Seven of 28 reached 3× Prost on median paired CPU, three on CPU and
  elapsed time in every round. Sharing the leading fields saved 38,759
  source bytes. Reused writes of 92 bytes improved in 16/16 longer
  pairs but slowed in 13/16 when editing one element. The generator
  stayed unchanged. [Reproduce field order and edits](evidence/writer-prefix-20261212/README.md)
- At `ac2160f` the fixed32 dev-loop trial removed a 64-byte allocation
  and improved 127/128 edited CPU pairs. The 92-byte edit with reused
  output rose from 0.69× to 0.82× Prost. Both builds met 3× on CPU
  and elapsed time in every round for 3/28 cases. Eight of 20 instruction
  controls exceeded the 1% limit, so the trial stayed out.
  [Compare first writes, repeats and redundant edits](evidence/packed-edits-20261212/README.md)
- The tuned `/v1/items` decode reached 1.03–1.23×. At `03f8352`,
  a reflected Person read took 311 ns and three heap requests (824 B) with the
  owning pool, 502 ns with a standalone descriptor and 304 ns with
  `prost-reflect`. Pooled parse/edit/encode took 418 ns against 731 ns.
  Replacing a registered schema 1,024 times released all retired tables.
  [Codec survey](evidence/codec-candidate-20261207/README.md) ·
  [Reflection and schema reloads](evidence/reflection-person-20261207/pool-reuse/README.md)
- Owned string-key map construction plus encode reached 1.80× Prost at eight
  96-byte keys and 0.89× at 64 keys. Transferring a 512-entry typed vector cut
  whole-message CPU from 17.93 to 12.42 µs with short keys. Collecting a
  borrowed 512-entry short-string HashMap took 19.31 µs and three allocations
  against 35.67 µs and 1,026 for Prost. Prost won all 14 already-owned inputs.
  [String keys](evidence/owned-map-keys-20261207/README.md) ·
  [Map input ownership and wire checks](evidence/map-bulk-construction-20261207/hashmap-stages.md) ·
  [Bulk construction](evidence/map-bulk-construction-20261207/README.md)
- Parsing a duplicate child and reading both values took 92.7 ns by default,
  37.7 ns with the child boxed and 26.7 ns in Prost. Boxing made forwarding an
  unread shared 32 KiB child 11.3× slower. A fused merge trial regressed.
  For a present empty metadata child alongside a borrowed 64 KiB body, field-local
  boxing reduced parse/read from 3.06 to 1.94 µs. Prost used 2.53 µs.
  Two proposed defaults saved a copy but slowed short nonempty controls and
  changed the backing slot visible to low-level callers. A private slice parser
  preserved that contract and reduced a leading-empty 64 KiB parse from 3.04 to
  1.94 µs. An ordinary 8-byte body without metadata slowed 1.8–6.3% across four
  captures. The shipping parser keeps its existing behavior.
  [Private slice trial and short-input controls](evidence/native-self-parse-20261207/empty-child-backing/borrowed-prefix/README.md) ·
  [Empty child and large forwards](evidence/native-self-parse-20261207/empty-child-backing/README.md) ·
  [Field-local boxing](evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md) ·
  [Fused merge trial](evidence/native-self-parse-20261207/second-occurrence/fused-merge/README.md) ·
  [Duplicate child allocations](evidence/native-self-parse-20261207/second-occurrence/README.md) ·
  [Owned and lazy reads](evidence/nested-read-20261203/README.md)

### gRPC client and server

[December 16, `a1ee165`](evidence/grpc-endpoints-20261216/README.md) held
Prost constant across 16 endpoint combinations. Paired whole-stack throughput
was 1.74× on plaintext unary and 1.95× on TLS unary. At four replies the
ratios fell to 0.91× and 0.99×. With the pbrs client fixed, Tonic had
lower four-reply p99 in all eight blocks.
In a [separate test](evidence/grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear),
Tonic led at first reply p99 in 15/16 plaintext blocks.
[RX-10f](evidence/rx-10f/README.md) found a longer wait for response
headers on pbrs with the default eight queue slots.
[RX-10g](evidence/rx-10g/README.md) measured 1.14 vs 3.80 task polls
per RPC on the server and 5.67 vs 4.46 on the same native client.
[RX-10h](evidence/rx-10h/README.md) traced 65,536 streams with as many
untraced controls. At eight slots, waiting for HTTP/2 acceptance and the
time from first poll to header submission both favored Tonic. The first
poll started sooner after dispatch on pbrs. Tracing shifted p99.

[December 14, `240cf1a`](evidence/grpc-endpoints-20261214/README.md) held the
Tonic server fixed to compare clients and the native client fixed to compare
servers. Median TLS unary throughput ratios were 1.18× and 1.28× respectively.
With four replies over TLS the native server took 1.37–2.08× as long as
Tonic at p99 with that client. The [warmup and full-body follow-up](evidence/grpc-endpoints-20261214/README.md#does-the-tls-delay-appear-before-the-first-reply)
split four pairs each. These are fixed-concurrency observations.
[Scheduled tests](evidence/grpc-endpoints-20261214/README.md#scheduled-load)
exceeded the generator lag limit even at 2,000 offers/s. Applying the same
check to the December 11 client runs below also excludes all 16 without
added reply gaps from matched-rate latency comparisons.

- With a fixed Tonic/Prost server, the native client served 99.19% and 99.68%
  of 16,000 four-reply offers/s. Tonic served 97.58% and 93.02%. Completion
  p99 was 2.30 and 2.31 ms for native, 2.74 and 3.90 ms for Tonic.
  Native requested about 13 kB per covered call against 33 kB for Tonic.
  Both missed the latency budget in one 2,000/s block and admission in
  both 32,000/s blocks. The dev-loop binary at `7235370` includes drain in
  successful RPCs/s. Earlier open-loop rates require a rerun before comparison.
  [Client rates, first reply, generator lag, CPU and allocations](evidence/grpc-client-four-reply-20261211/README.md)
- A separate dev-loop trace at `300b61a` recorded 3,169 of 6,595 rejections
  at 32,000/s with all 32 task starts pending when sampled. In those cases,
  arrivals scheduled at least 1 ms apart reached the permit check within
  62.134 µs. The slow-service control had zero such cases in 2,176 rejections.
  [All offers, clock definitions and replay](evidence/grpc-offer-trace-20261211/README.md)
- A separate timer worker reduced rejections from 8,154 to 393 of 16,384
  offers at 32,000/s across both clients and blocks. At 2,000/s it increased
  completion p99 and client CPU per covered call in all four comparisons.
  Both timers missed the generator headroom requirement. The candidate
  remains an [archived experiment with all 56 cells](evidence/grpc-constant-pacing-20261211/README.md).
- With a fixed Tonic server, the native client reached 1.19× unary and 1.41×
  four-reply throughput. With a fixed native client, the native server reached
  1.50× unary and 0.80× four-reply throughput. Three newer shared-core
  four-reply blocks reached 0.98×, 1.07× and 1.11×. Native requested 23.8 kB
  per stream and Tonic 30.5 kB in separate allocation runs. Unboxing the native
  request read raised first-reply and completion p99 in all three paired blocks.
  [Fixed endpoints](evidence/grpc-matched-endpoints-20261203/README.md) ·
  [Dispatch CPU, allocations and negative timing result](evidence/grpc-stream-future-copies-20261207/README.md)
- At 200 offered RPC/s native had lower p99 and Tonic lower p50. At eight in
  flight, with 16 replies and eight producer slots on both servers, native
  reached 1.11× and 1.83× Tonic throughput. With 16 slots it reached 1.10× and
  1.48×. With four replies and 16 slots the faster server changed between blocks.
  [Matched producer depth](evidence/grpc-response-channel-depth-20261207/README.md) ·
  [Fixed payloads](evidence/grpc-stream-shapes-20261203/README.md) ·
  [Paced and burst streams](evidence/grpc-paced-replies-20261207/README.md) ·
  [Trailer scheduling](evidence/grpc-writer-availability-20261207/terminal-grant/README.md)
- With the fixed native client and each server on separate physical cores of one
  host, native served 99.56% and 99.73% of 16,000 offered four-reply RPCs/s.
  Completion p99 was 2.41 and 2.18 ms. Tonic served 98.29% and 97.49%, with
  p99 of 2.60 and 3.03 ms. The preset budget required 99% served, zero RPC
  failures and p99 ≤5 ms. Both servers missed admission at 32,000/s. Tonic met
  the budget twice at 8,000/s and native once. The frozen binaries, two blocks
  and shared host leave sustained capacity and candidate transport speed open.
  [Offered calls, rejections, CPU, allocations and replay](evidence/grpc-four-reply-offered-load-20261207/README.md)
- At 256 offered RPC/s the native 4 KiB boundary added one socket write per
  stream. Paired completion p99 changes had opposite signs. For 4,096 DATA
  bytes, copying cut writes from 99 to 66 over 32 streams and worsened p99
  in two of four blocks. Generated Prost server request mapping saved three
  allocation requests (244 B) when the handler took only the message.
  Release throughput and latency for that change remain unmeasured.
  [Same-payload A/B](evidence/grpc-data-chain-boundary-20261207/same-payload/README.md) ·
  [Paced boundary and CPU](evidence/grpc-data-chain-boundary-20261207/warmed-load/README.md) ·
  [Request mapping and whole-server allocations](evidence/grpc-unary-envelope-allocations-20261207/README.md)

The [parity audit](parity.md) tracks Edition 2024 and official gRPC coverage.
The measurements above apply to the source revisions named in each linked record.

## Current standing

| Category | Standing | Evidence / note |
|---|---|---|
| A1 fresh encode | unmeasured | Direct first-encode-after-parse and construction diagnostics now exist; historical tonic fresh cells were derived estimates |
| A2 cached encode | unmeasured | Local tables and process gates exist; no controlled-host paired intervals |
| A3 owned decode | unmeasured | Local diagnostics exist; `rpc_sparse`/`tags_32` gates are smoke checks |
| A4 borrowed decode | unmeasured | buffa-view rows; person/TAT sit in an explicit ~3% non-gated band |
| A5 parse+touch | unmeasured | tonic survey checks all populated fields/payload bytes; semantic coverage and independent qualification remain BM-03/SB-15 work |
| A6 merge | unmeasured | Local comparisons cover [typed scalar merge](evidence/scalar-merge-20261213/README.md), [pre-encoded bytes](evidence/varint-merge-20261213/README.md), [reused output buffers](evidence/reused-id-20261213/README.md), [freshly encoded versus prebuilt updates](evidence/merge-input-20261213/README.md) and [reading a fresh copy](evidence/merge-input-20261213/copy/README.md). Controlled runs are pending. |
| A7 size | unmeasured | No measurements |
| A8 clone | unmeasured | [One-host kernel comparison](evidence/kernel-clone-20261207/README.md) covers five Google-generated message shapes. Generated pbrs versus Prost and independent-host qualification remain open. |
| A9 JSON encode | unmeasured | Not gated, no table |
| A10 JSON decode | unmeasured | Not gated, not measured |
| A11 text | unmeasured | Not gated, not measured |
| A12 dynamic decode | partial | [Native vs prost-reflect](evidence/reflection-person-20261207/field-lookup-empty/README.md) covers dense, sparse, unknown, required and empty messages. The shipping pool-less four-field parse took 403 ns against 250 ns for its peer. Matched C++/upb, hyperpb and independent-host comparisons remain open. |
| A13 allocations/retained | unmeasured | Counting-allocator snapshots exist; upb C arenas and borrowed input buffers are excluded, so total-memory comparisons remain open |
| A14 1–64 MiB | unmeasured | [Packed fixed32](evidence/packed-fixed-20261212/README.md#first-write-cost) covers 1 and 5 MB and MiB locally. SB-13 reaches 8 MiB. The 64 MiB matrix remains open. |
| A15 mutate-then-encode | unmeasured | Diagnostic declares no winners |
| B1 generation time | unmeasured | SB-09 has five-repeat seeded and realistic-corpus diagnostics; pbrs wins and loses depending on corpus/peer |
| B2 generator RSS | unmeasured | SB-09 reports process RSS, with sampling/shared-page limits |
| B3 generated bytes | unmeasured | SB-09 shows substantial output-size losses; profile/feature equivalence matters |
| B4 clean check | unmeasured | SB-09 reports broad pbrs losses; GN follow-up records measure reductions |
| B5 incremental check | unmeasured | Included in SB-09, not qualified across controlled hosts |
| B6 release build | unmeasured | SB-09 reports broad pbrs losses; later changes need a full matched rerun |
| B7 build RSS | unmeasured | Included in SB-09; same qualification gap |
| B8 binary size | unmeasured | Included in SB-09; historical six-message pair is not the whole matrix |
| B9 no protoc/no C | unmeasured | The [Rust frontend proposal](rust-frontend.md) awaits a maintainer decision. Integration and a packaged no-protoc consumer remain CG-17/18. |
| C1 unary latency | unmeasured | SB-01 fair rerun favors pbrs p50, tonic empty-unary p99; old mismatched-settings tables are invalid |
| C2 QPS/core | unmeasured | [Fixed-server client sweep](evidence/grpc-client-four-reply-20261211/README.md) found low-rate generator lag. Controlled scaling and host headroom remain open. |
| C3 streaming msgs/s | unmeasured | Fair rerun favors pbrs server-stream/upload, tonic ping-pong; still local diagnostic |
| C4 large messages | unmeasured | SB-01/SB-13 diagnostics exist; no qualified network campaign |
| C5 instructions/RPC | unmeasured | A 72-capture allocation-instrumented server diagnostic improves selected source costs; native shipping CPU and client coverage remain open |
| C6 memory | unmeasured | A recorded 2,400-capture matrix retains large gzip and identity byte losses; retained-memory qualification remains open |
| C7 time to first RPC | unmeasured | SB-12 same-process diagnostic favors tonic; no qualified external-peer campaign |
| C8 CPU/RPC matched load | unmeasured | SB-11 open-loop harness exists; smoke is not a controlled campaign |
| D1 latency at load | unmeasured | grpc-go tables are separate-process but one host, best-of, no intervals |
| D2 QPS (queries per second)/core in SLO | unmeasured | [Four-reply admission and p99](evidence/grpc-four-reply-offered-load-20261207/README.md) cover four offered rates on one host. Sustained capacity and independent repetitions remain open. |
| D3 streaming/core | unmeasured | grpc-go ping_pong/upload tables unqualified (contended, best-of) |
| D4 CPU/allocs per RPC | unmeasured | Native counter and selected instruction campaigns retain losses; native CPU and full cross-peer qualification remain open |
| D5 memory per conn | unmeasured | SB-12 diagnostics and scale scenarios exist; 100k topology/OS limits need qualification |
| D6 accept/TLS rate | unmeasured | Native TLS diagnostic and scale runner exist; required-peer comparisons remain open |
| D7 overload fairness | unmeasured | RT-07 diagnostic explicitly unqualified |
| D8 multi-core scaling | unmeasured | No stage-3 runs |
| E1 grpc_bench-style | unmeasured | SB-17 diagnostic ran; emulated client and shared Docker host limit interpretation |
| E2 WorkerService | unmeasured | SB-10 async scenarios ran; SB-21 claim definitions need full accounting and repeat-order integration |
| E3 TLS | unmeasured | Plaintext/TLS counters cover 1/64 KiB and one/16 in-flight calls; qualified latency/CPU/network comparison remains open |
| E4 compression | unmeasured | Complete-input handling and finite work limits are included in the passing current workspace; comparative measurements remain open |
| E5 real-network RTT | unmeasured | No stage-3 runs |

## Correctness and delivery gates

These are eligibility checks for a performance claim, not speed rankings.
Use the [current status](status.md), task records, and CI for the exact revision
being measured.

| Category | What is delivered | What still needs proof |
|---|---|---|
| F1 conformance | Conformance and upstream-Rust compatibility harnesses | All required checks pass at the campaign source revision |
| F2 interop | Go, C++, and tonic interop harnesses; complete-input handling at 90201458 | Required directions/features and resource limits pass at the campaign source pin |
| F3 HTTP/2 negatives | Negative tests and upstream HTTP/2 probes | Required negative/flow-control checks pass at the campaign revision |
| F4 gRFC coverage | Implementations and tests tracked in GF/CH/XD task lanes | Claim only the implemented subset; check each required card |
| F5 xDS interop | xDS contracts and implementation work | Independent control-plane coverage for the claimed behavior |
| F6 fuzz/Miri | QG-01 policy, targeted Miri workflow, QG-02 fuzz campaign tooling | Passing artifacts and sustained campaign coverage for the measured revision |
| F7 dependency audit | QG-04 feature-resolved audit and CI job | Audit passes for each advertised shipping profile at the measured revision |

## Benchmark claims

The counter and instruction examples below come from the
[October 22 streaming record](evidence/grpc-streaming-20261022/README.md),
except where another record is linked. Their original source and settings
apply. They do not qualify current shipping CPU, latency, throughput or an
overall speed ranking.

| Statement | Categories | Evidence limit |
|---|---|---|
| Selected 1 KiB gzip allocation reductions | C6, D4 | Matched 2,400 captures per revision; selected 1 KiB, one-in-flight cases |
| Large gzip allocation-byte regressions | C6, D4, E4 | 64 KiB upload server bytes rise 9.0% with prost and 10.6% with pbrs against the old source; shared-host cumulative requests |
| Selected server instructions retain regressions | C5, D4 | 144 captures, 25/50-call samples and three-repeat ranges; full instruction scope not run |
| [Historical codec and RPC tables](benchmarks.md) | A–E | Archived source and original host/ownership limits apply |
| [Historical 7,200-capture counter matrix](evidence/grpc-counter-matrix-20261009-abeb/README.md) | C5, C6, D4 | Invalid for declared concurrency; the generator used four workers |

The [previous claim mapping](https://github.com/mingley/pure-protobuf/blob/99eccf209fd4cda28c992b7b8855531a31c2d249/docs/scoreboard.md#benchmarksmd-claim-mapping)
retains the detailed verdicts for the archived tables.

## Next evidence to produce

1. For RX-10, split [the interval before header submission](evidence/rx-10h/README.md) into request validation and producer startup. Check early metadata, cancellation and backpressure with tracing off. Verify generator headroom before using any SB-22 rate. The [timer trial](evidence/grpc-constant-pacing-20261211/README.md) did not qualify either client.
2. Complete the remaining SB-21/SB-24 accounting and peer-setting evidence, including observed TLS parameters, equivalent compression and rate limits. SB-23 already produced usable base/head pairs. SB-20 needs 30 compatible samples before selecting blocking thresholds.
3. QG-05 delivered its recovery evidence. QG-06 still needs terminal current-backend resource and soak results. SB-15 and SB-22 require repeated matched x86_64 and arm64 campaigns with the actual corpora, declared concurrency, losses and intervals.
4. Generate the SB-16 scoreboard from the qualified raw artifacts and link the correctness gates for each measured revision.

The [living gap audit](gap-audit.md) also lists lower-cost kernel, bindings and transport experiments that can proceed now.

## Win rules

- **Dev-loop guidance** (SB-03/04): instructions or allocations fall ≥2% on
  targeted cells; no primary cell regresses >1% (2% RPC cells); F
  gates green. These are local comparison defaults; CI remains advisory until
  SB-20 calibrates the thresholds from observed noise. Never leadership.
- **Qualified** (SB-15/22/16): contract §6–§10 — dedicated x86_64
  and arm64 hosts, 5+ randomized paired runs, 95% intervals,
  the §7 margins for each [product goal](#product-goals).
- **Wording** (§10.2): every claim names cells, peer versions,
  hosts, budgets, intervals. No universal "fastest" claims.
