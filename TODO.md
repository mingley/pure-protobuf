# What to work on next

Start with the [per-case benchmarks](docs/benchmarks/README.md). Our
[minimum target](docs/scoreboard.md#product-goals) is **1.5× in every case**
against C upb, Prost and Tonic. Prioritize the Google-generated kernel
and gRPC server, then the client. Run independent work in parallel,
including generated bindings, feature parity and conformance. Measure the
two endpoints separately. Track 2× and 3× as stretch goals. The
[living gap audit](docs/gap-audit.md) links each priority to its evidence and next test. The
[performance program](docs/plan/world-class/README.md) defines the required
comparisons and checks. The [task cards](docs/plan/world-class/tasks.json) carry
acceptance criteria and dependencies.

## Next checks from the December 16–17 measurements

- [ ] **Kernel · UK-07ai.** [Cloning 1,024 distinct eight-byte values](docs/evidence/kernel-neighbor-copies/README.md) still costs 27.41 µs against 6.57 µs for C upb. Test independent short payload storage. Verify edits after donor drop, arena fusion and clearing under both allocators.
- [ ] **Server · RX-10v.** [404 trailer writes](docs/evidence/rx-10v/worker/README.md) followed matching DATA. Check whether those trailers were ready before the preceding socket write. Compare first-reply p99 with tracing disabled.
- [ ] **SX server · RX-13.** Keep the [buffer trial](docs/evidence/sx-frame-growth/reserve/live/README.md) out of production. Saturated plaintext p99 rose in four of four pairs. Retry at a common offered rate with a fixed p99 and error budget.
- [ ] **Client · CL-09p.** [Separate send completion from receive entry](docs/evidence/cl-09p/lag/README.md) on isolated CPUs. Verify load generator headroom before ranking client deadline policies against Tonic.
- [ ] **Generated bindings · PK-14.** Measure private slices, retained backing memory and the five other fixed-width types. The [80 fixed32 cases](docs/evidence/packed-fixed-shared/README.md) cover one field. The [broader Prost survey](docs/benchmarks/README.md#generated-rust) still has 60 losses.
- [ ] **Conformance · UK-08.** Recheck the [recommended UTF-8 extension failure](docs/gap-audit.md#local-compatibility-checks-on-december-1617) with two distinct extendees and the original Google runner. Keep unsupported RPC cases visible in the [interop record](docs/evidence/sv-09h/README.md#peer-coverage).

Keep the [full SX grid](docs/gap-audit.md#sx-benchmark-coverage), [feature gaps](docs/parity.md) and independent-host confirmation open. Use the [qualification rules](docs/benchmark-contract.md) before making a general performance claim or reporting numbers upstream.

Michael Ingley coordinates assignments and reviews. A card marked `done`
means its recorded deliverable was accepted; it does not certify the whole
product. Older [foundation cards](docs/plan/tasks.json) remain authoritative
where they have not been handed to newer cards.

## Production gRPC target

Build the fastest fully featured production gRPC client and server, with
applicable gRFC and official SDK feature parity. Compare throughput at the
same p99 and error budget. Compare p50 and p99 at the same offered load.
The [release TCP results](docs/benchmarks/release-v0.2.2.md#grpc-over-tcp)
remain workload-specific. Use the [full gRFC inventory](docs/grfc.md) and
[pinned peer cases](tests/interop/cases.json) alongside this priority matrix.

| Capability | Current evidence | Next qualification |
|---|---|---|
| Standard binary metadata | Implemented. CH-09 recorded ordinary echoes against Go and C++ in both directions. The native parser decodes padded and unpadded peer values in one pass. Joined header values have a registry-h2-to-native unary regression in `interop_assertions`. grpcio 1.86.0 echoed an ordinary binary value with the native server, but its own server returned INTERNAL for a raw `AQ==,Ag` field. | Exercise joined initial metadata and trailers across a proxy in both directions. |
| G1 negotiated binary metadata | Missing. Draft G1 specifies HTTP/2 setting `0xfe03` and NUL-prefixed values. Ordinary base64 echoes exercise the default protocol. | Establish a supporting official peer and deployment need before implementing the draft extension. |
| Original HTTP/2 interop probes | Partial. The [December 7 candidate Go job](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701534) passed eight local client cases and two local server probes. Its original server framing and TLS runner recorded two unrun cases because the pinned upstream checkout was unavailable. | Run the original probes on the pinned source in the existing [interop harness](tests/interop/README.md). Record original client and server results independently. |
| A2 DNS service configs | A live channel can switch between sticky and round-robin routing. Tests cover actual destinations, an open stream, cancellation and invalid updates. [Native and Go results](docs/evidence/grpc-a2-dns-20261208/README.md#native-load-balancer-refresh) | [Startup recovery and caller defaults](docs/resolver-contract.md#recovering-from-an-invalid-first-dns-config) now work on main. [Native and Go agree on pending unary request limits](docs/evidence/grpc-a2-dns-20261208/README.md#limits-on-a-waiting-request) when the connection is delayed. Check streaming and TLS separately. |
| A6 retries | Partial. All four native call shapes settle the shared retry budget. The upload and bidi tests corrected 17 previously wrong decisions in 24 cases. The policy parser accepts integer and case-insensitive status codes for retry and hedging. Both official clients replayed a two-message upload after trailers-only UNAVAILABLE. The native client sent it once. [Status-code results](docs/evidence/grpc-a6-status-codes-20261207/README.md) · [Closed and live uploads](docs/evidence/grpc-a6-closed-upload-replay-20261207/README.md) [Request-stream results](docs/evidence/grpc-a6-request-stream-throttle-20261207/README.md) · [Sequential attempts](docs/evidence/grpc-a6-throttle-20261207/README.md) · [Hedging](docs/evidence/grpc-a6-hedge-throttle-20261207/README.md) | Resolver changes now preserve the channel budget and settle calls already in flight. Qualify bounded replay for preclosed uploads before live or bidirectional inputs. [Resolver behavior](docs/service-config.md#8-throttling) |
| A18 TCP user timeout | Implemented on native Linux clients and servers. [Socket-option tests](pbrs-grpc/src/tcp.rs) check the timeout applied to connected and accepted sockets. | Connection-loss timing under packet loss remains unmeasured. |
| A72 OpenTelemetry tracing | Partial. Native servers extract repeated W3C `tracestate` in wire order and preserve the trace parent when a vendor key repeats. Clients omit invalid duplicate or oversized application state. [Wire order and key boundaries](docs/evidence/grpc-w3c-tracestate-20261207/README.md) · [Rust and Python duplicate-key checks](docs/evidence/grpc-w3c-tracestate-20261207/duplicates/README.md) | Finish client and terminal streaming spans and binary propagation. Preserve the 14-byte system-ID case when the Rust SDK can represent it. |
| A61 dual-stack addresses | Partial. Resolver-managed `pick_first` races full handshakes. After `f1677ea`, its [connection-attempt delay](docs/guides/transport-controls.md#race-resolved-addresses) is configurable. Static and watched plaintext balanced channels also accept DNS names. | Qualify grouping multiple addresses under a single resolver endpoint, destination sorting, changing DNS answers and balanced TLS. |
| Native source IP and Tonic endpoint migration | The `0.1.2` candidate supports same-family IPv4/IPv6 source selection, OS-assigned ports and clearing an inherited bind. [Native and Tonic socket tests](pbrs-grpc/tests/transport_policies.rs) cover actual loopback dials. | Qualify mixed-family resolution and per-endpoint policy in balanced deployments. |
| Edition 2024 repeated/map closed enums | The generator rejects both shapes. [Reflection](docs/edition-2024.md#exclusions-blocking-a-full-2024-claim) preserves rejected map entries after `f1677ea`. The [nine-vector oracle](tests/fixtures/edition2024/README.md) covers C++ 36.1 and Python/upb 6.33.1 and 7.36.1. Duplicate value tags in a single entry and wide unknown varints have additional peer differences. | Decide how pbrs encodes wide unknown varints, then test generated Rust reads, edits and open-reader round trips before enabling either shape. |
| A51 ORCA | Implemented and tested. CH-06 records grpc-go wire goldens and per-call and out-of-band support. | Retain both directions when changing load-report encoding. |
| Language-specific and governance proposals | Not applicable to cross-language wire parity. | Track applicable Rust SDK APIs separately in the [parity audit](docs/parity.md). |

For each client comparison hold the server and codec fixed. For each server
comparison hold the client and codec fixed. Alternate native and Tonic runs
over TCP with the same host, build flags, payload, concurrency, TLS mode,
flow-control settings and warmup. Record throughput, p50/p99, endpoint CPU
per RPC and allocation count/bytes per RPC for unary and streaming. Retain
raw paired samples, source revisions and losses. Run allocation instrumentation
separately from timing. Report codec-only and whole-stack results separately.
Record validated user-visible changes under Unreleased for the next crate update.

For a matched-codec reference, the two large-unary loopback runs on
`9f10505c` measured native/Tonic p99 at 487.1/488.4 and 440.6/479.1 µs.
Both used pbrs messages. The 1.3 µs margin in the first run leaves little
room for host variance. Repeat with one endpoint fixed and collect endpoint
CPU and allocation counts for this large-unary case before attributing a gain to either side.
[Run settings, raw samples and cross-host results](docs/benchmarks/native-data-20261123.md)

The [matched Prost endpoint screen](docs/evidence/grpc-matched-endpoints-20261203/README.md)
on `bc4f20b` isolated each endpoint on one Linux host with 1 KiB calls. With
the native client fixed, the native server reached 1.50× Tonic throughput on
unary and 0.80× on four-reply streams. Streaming p99 was 1.88× Tonic's across
paired medians. Use this case to profile per-stream allocation and scheduling,
retaining unary, long streams and a fixed Tonic peer as controls.

On December 7, three fixed-native-client, shared-core blocks reached
0.98×, 1.07× and 1.11× Tonic throughput for 4 × 1,024-byte replies.
Native requested 23.8 kB per stream and Tonic 30.5 kB in separate allocation
runs. Removing a nested request-read box saved 3,256 bytes of future storage
per call but increased first-reply and completion p99 in all three blocks.
Keep the box.
[Generated service, raw cells and rejected trial](docs/evidence/grpc-stream-future-copies-20261207/README.md)

A later separate-core test offered 4,096 calls per rate and block. At
16,000 four-reply RPCs/s native served at least 99% with completion p99
below 5 ms in both blocks. Tonic missed the admission floor twice. At
8,000/s Tonic met the budget twice and native once. Both missed it at
32,000/s. [Historical server study](docs/evidence/grpc-four-reply-offered-load-20261207/README.md)

The [fixed Tonic server comparison](docs/evidence/grpc-client-four-reply-20261211/README.md)
uses a corrected throughput clock that includes drained calls. In that local
study the native client met the budget twice at 8,000 and 16,000 offers/s.
Both clients missed a low-rate block. In a [separate diagnostic](docs/evidence/grpc-offer-trace-20261211/README.md),
3,169 of 6,595 rejected offers at 32,000/s had all 32 task starts pending
when sampled. The [SB-27d timer trial](docs/evidence/grpc-constant-pacing-20261211/README.md)
reduced overload rejections but worsened low-rate p99 and client CPU.
Keep the patch out of the benchmark. SB-22 needs verified generator
headroom, independent hosts and sustained load.

Sizing the response scratch space to the producer channel cut requested bytes
by 12% on the four-reply case. Tonic still had lower short-stream p99 and higher
128-reply throughput in all six subsequent fixed-native-client blocks.
[Before/after and Tonic controls](docs/evidence/grpc-matched-endpoints-20261203/README.md#smaller-response-batch-reservation)

At fixed 4 KiB total response payload, the native server delivered 0.90×
Tonic's four-reply throughput and 0.74× its sixteen-reply throughput across
paired medians. In traces of 16 × 244 byte replies, at least 81 of 96 native
RPCs sent one full DATA frame and wrote their trailers separately, even
though all DATA frames fit under the writer's copy threshold. At 4,080 DATA
bytes, all 384 burst calls had the stream's trailer queued when final DATA
was selected. With sixteen replies and eight concurrent calls, 55 of 96
had enough encoder space for the trailer but another stream ran and the
writer flushed first. With one call in flight, both shapes sent their own
trailer next in all 192 calls. Prioritizing one queued trailer grouped it
with DATA on 73/96 calls, up from 8/96, but total server writes rose from
141 to 142. First-reply p99 rose 29.8% and server CPU/RPC rose 12.9% across
paired medians. The matched clean native server reached 35,105 RPC/s against
Tonic's 25,889 in this closed-loop case. A separate trace recorded 139 writes
per 96 calls with both native schedulers. Both sent initial headers alone 96
times. On four-reply streams the shipping scheduler did this only eight times.
Across 392 instrumented calls the writer never had the same stream's first
DATA queued when it selected initial headers. The first drain returned eight
messages on every sixteen-reply burst. Keep immediate headers. At matched application queue depths, the native server
reached 1.11× and 1.83× Tonic's sixteen-reply throughput in the two eight-slot
blocks. Sixteen slots nearly eliminated sends that had to wait, but raised
native requested bytes per RPC and moved tail latency in opposite directions
across blocks. Keep the eight-slot default. Next, hold the application queue
constant and measure the writer and trailer scheduling under paced offered
load with a warmed connection and a separate load-generator core. Use
`load --warmup-rpcs` on the connected client. The crossed traces verified
that three warmup and five measured streams shared the same TCP connection.
At exactly 4,096 DATA bytes, a same-payload copy trial cut socket writes but
worsened completion p99 in two of four blocks. Keep chaining at this size.
Next, collect endpoint CPU during the measured phase and compare admitted
throughput at the same tail-latency budget.
[Same-payload timing, CPU, allocation and wire results](docs/evidence/grpc-data-chain-boundary-20261207/same-payload/README.md)
[Warmup verification in four native/Tonic pairings](docs/evidence/grpc-load-warmup-20261207/README.md)
[Equal-depth Tonic comparison, CPU, allocations and framing](docs/evidence/grpc-response-channel-depth-20261207/README.md) · [Throughput and allocation costs](docs/evidence/grpc-stream-shapes-20261203/README.md) · [Warmed 4 KiB boundary, per-block tails and costs](docs/evidence/grpc-data-chain-boundary-20261207/warmed-load/README.md) · [Writer trace](docs/evidence/grpc-writer-availability-20261207/README.md) · [Timed trial and rejection](docs/evidence/grpc-writer-availability-20261207/terminal-grant/README.md) · [Socket writes and CPU samples](docs/evidence/grpc-writer-availability-20261207/write-mix/README.md) · [First DATA availability](docs/evidence/grpc-writer-availability-20261207/first-data/README.md)

## Start here

Run these from the repository root:

```sh
python3 scripts/plan-lint.py
python3 scripts/plan-status.py --summary
python3 scripts/plan-status.py --ready
python3 scripts/plan-status.py --card UK-07ai
```

The ready list is generated from both card files, including their dependency
and reconciliation gates. It excludes claimed and blocked work. It is a list
of eligible work, not an instruction to start every lane at once.

## Current priorities

The [October 29 runtime and codegen record](docs/evidence/runtime-and-codegen-20261029/README.md)
records smaller descriptor output and measured repeated-field and varint
changes. Prioritize lazy nested reads, sparse and non-LTO packed parsing, map
construction and warm access, and remaining transport losses. Measure large
consumer builds and verify missing parity and deployment cases before claiming
a general lead. The [parity summary](docs/parity.md) tracks API and deployment
gaps.

The Google-generated kernel now spends 283 ns parsing and reading eight
occurrences of field 64, down from 502 ns. The same operation took 126 ns in
upb and 139 ns in C++. Profile the remaining parse, ownership and destruction
costs on this input and on six ordinary scalar fields. Include field 4095
as a control. It slowed up to 3.8% on one release binary layout.
[Matched wire, CPU, allocation and conformance results](docs/evidence/kernel-upb-lifecycle-20261207/dense-prefix/README.md)

Generated default map setters can now take an owned vector of typed entries.
A 512-entry short-key vector took 12.42 µs to build and serialize, down from
17.93 µs with per-entry appends. For borrowed `HashMap<String, String>`
input, collecting from references took 19.31 µs for 512 short entries,
against 35.67 µs for Prost. In the already-owned case, conversion cost
put pbrs at 33.66 µs against 24.30 µs. Verify that gap on an independent
host before changing the storage or generated setter. Prior index and
constructor trials slowed other map workloads.
[Map ownership and per-stage costs](docs/evidence/map-bulk-construction-20261207/hashmap-stages.md)

Native generated Prost handlers that consume a unary request without reading
its extensions now avoid three allocations totaling 244 bytes during request
mapping. The next transport comparison should measure this revision on both
server and client at a matched offered load, recording CPU, p50, p99 and
throughput alongside the allocation counts.
[Generated TCP server and Tonic controls](docs/evidence/grpc-unary-envelope-allocations-20261207/README.md)

Use Rust 1.100.0. The codec survey covers 28 fixtures and five operations.
Run `python3 tonic-bench/summary.py survey.txt --losses` to see each slower
fixture. Retain the raw samples, including ties and losses.
[Workload index](docs/benchmarks.md) · [Run the survey](docs/benchmarks/running.md#message-codecs)

1. **Full reads and first encode.** Profile materializing a recursive child
   at depths four and eight. A specialization cut depth-eight full reads by
   4.5% across four pairs, but raised parse-only time by 1.3% there and by
   4.4% on a 32-byte blob. Keep both controls and the generated binary size
   in the comparison. Profile `rpc_sparse_path` and `envelope` owned decode,
   which both trailed upb in five AMD runs. Use the release scorecard to
   select the remaining first encodes.
   [Focused read](https://github.com/mingley/pure-protobuf/actions/runs/44676444591/artifacts/14601979831) ·
   [Repeat and size](https://github.com/mingley/pure-protobuf/actions/runs/44676803807/artifacts/14602394883)

   On the [matched recursive consumer](docs/evidence/nested-read-20261203/README.md),
   depth-eight full traversal took 482 ns for the default lazy representation,
   164 ns for owned children and 173 ns for Prost. For root-only access the
   default took 107 ns. A proposed reuse of a child wire window helped the
   depth-eight case but slowed depth four. A second prototype cut shared
   four-node parse CPU by 16–21% across the original and rebuilt consumers.
   Duplicate-child parse cost rose by 10–14% in the original separate
   binaries and 1–5% on rebuilding. The generator change remains unshipped.
   A separate change cut the cost of materializing an unread duplicate
   child from 40.2 to 34.8 ns, but slowed complete borrowed-slice parsing and
   reading by 6.6–9.3% across four comparisons. The shipping parser took
   97.3 ns there and Prost took 28.5 ns. A follow-up measured the regression
   during parsing before parent destruction. Omitting the retained input
   in the scalar case saved about 2 ns, but a nested control lost 32,774
   shareable bytes. Fusing the two lazy merges raised second-merge CPU by 26%.
   The existing boxed selector cut duplicate parse and full read from 92.7 to
   37.7 ns. Prost took 26.7 ns. Keep the lazy default for forwarding, where a
   boxed 32 KiB child lost its shared input and cost 11.3× the CPU. Profile
   materialization without discarding the first shared span.
   [Choosing boxed storage per field](docs/evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md) ·
   [Fused-merge trial](docs/evidence/native-self-parse-20261207/second-occurrence/fused-merge/README.md) ·
   [Generated consumer, allocation and lifetime measurements](docs/evidence/native-self-parse-20261207/second-occurrence/README.md)

   The official Rust binding kernel now takes four heap requests to create
   the six-field message. Linking arena nodes removed one request and cut
   eight-message fusion CPU by 22–24%. C upb takes one request and still
   uses about half the CPU on the 23-byte decode. Generated C++ used
   64 ns to decode, read all six fields and drop the arena, against 163 ns
   for pbrs after borrowing resolved descriptors through the decoder.
   Borrowing improved parse and drop by 1.063× and 1.069× in two paired
   captures. Empty input still favored the previous Rust build. Moving map
   finalization out of line left the six-getter caller at 0.994× and 0.993×
   stock speed on the same host. On those same 23 bytes, strict parsing used
   1.023× and 1.011× the CPU of partial parsing in paired captures. Both
   requested 310 bytes. The partial API also accepted incomplete required
   fields. Keep strict validation in comparisons with Google. Grouping 16
   scalar inputs under one owner reduced 64 allocation requests to four.
   At the same lifetime and with the same typed reads, C upb still used 65%
   of Rust CPU. Nested children and maps retained memory until owner drop.
   In a trial, storing a single unknown varint directly saved one allocation
   and 120 requested bytes. It also slowed the 68-field oneof control by about
   9% in two runs of the ordinary minimal-feature binary. Keep that variant
   experimental and profile the oneof before changing the shared field layout.
   [Unknown-field trial and Google upb comparison](docs/evidence/kernel-upb-lifecycle-20261207/unknown-first/README.md) ·
   [Fresh and reused generated messages](docs/evidence/kernel-upb-lifecycle-20261207/message-reuse/README.md) ·
   [Map finalization trial](docs/evidence/kernel-upb-lifecycle-20261207/map-finalization/README.md) ·
   [Strict and partial parsing, nested controls and replay](docs/evidence/kernel-upb-lifecycle-20261207/required-validation/README.md)

   Profile the separate slot and presence allocations while preserving the public
   `MsgData.has: Vec<bool>` representation. Keep depth-four parsing, fusion
   and teardown controls. Extend the C++ reader to nested messages and
   repeat on an independent host.
   [Borrowed descriptors and nine workload controls](docs/evidence/kernel-upb-lifecycle-20261207/borrowed-fields/README.md) ·
   [Stage breakdown](docs/evidence/kernel-upb-lifecycle-20261207/stages/README.md) ·
   [Arena measurements](docs/evidence/kernel-upb-lifecycle-20261207/first-message/README.md) ·
   [Generated C++ reader](docs/evidence/kernel-upb-lifecycle-20261207/cpp/README.md) ·
   [Resolved field writes, sparse controls and allocator counts](docs/evidence/kernel-upb-lifecycle-20261207/resolved-fields/README.md)

   A clone now copies only the live bytes of each string field. For an
   overwritten 1 KiB name, requested bytes fell from 9,866 to 1,305 and
   the new code used 23% of its previous CPU. Four nested messages still
   take 13 heap requests to clone, against one for C upb and one for C++.
   Use that shape to test alternatives for field storage. Retain empty,
   scalar, string and reused-destination controls. [Clone comparisons](docs/evidence/kernel-clone-20261207/README.md)

   Google's official Rust testee completed its v35.1 required run with both
   the Rust kernel and C upb. It skipped JSON and text. Enforcing recommended
   behavior exposed the same invalid UTF-8 string extension on both backends.
   Qualify extension registration separately from ordinary field validation.
   [Runner output, skips and extension controls](docs/evidence/kernel-google-conformance-20261207/README.md)

   For UK-04, version the field descriptor so a verified and permissive
   string can coexist in one table. With unmodified Google-generated code,
   the current kernel matches 56/72 field decisions and accepts invalid
   bytes in 16 verified fields. A trial flag restored 72/72 but broke an
   external struct literal. A manual table can also occupy the same table
   and field addresses as a generated one. Preserve those ownership and
   source-compatibility cases alongside the bytes and map controls.
   [Google Rust, direct C/upb and public ownership tests](docs/evidence/kernel-utf8-20261207/mixed-ownership/README.md)

   Google's generated Rust bindings now read and write sparse field numbers
   through field 536870911 in the [51-case Google Rust and C upb comparison](docs/evidence/kernel-sparse-fields-20261207/README.md).
   Keep the 1/64/4095 shape as a correctness control before timing sparse
   decode. In Google's generated Rust maps the scalar and closed-enum lookup cases
   now agree with both peers in 59/59 cases. The 105 message-valued inputs
   also match on strict or partial parse and typed lookup. Google reparsed
   all 62 successful outputs to the expected result. Nine forwarded unknown
   entries have different tag ordering. Extend required-field coverage to
   nested children and oneof replacements beyond these direct map values.
   [Map defaults](docs/upb.md#map-defaults-in-googles-generated-rust-bindings) ·
   [Encoder depth and in-memory operations](docs/evidence/kernel-encode-depth-20261207/README.md)

   Keep the owning pool when repeatedly parsing dynamic messages. Reading
   a reflected Person took 311 ns with its pool, 502 ns with a standalone
   descriptor and 304 ns with `prost-reflect`. Replacing a warmed schema
   1,024 times previously retained another 5,752,732 bytes. The fixed pool
   retained zero additional bytes in this case. Keep the original pool
   with old descriptors during reloads. Profile the pooled empty and sparse
   cases before adopting a new dispatch or storage design.
   [Owning, standalone and foreign descriptors](docs/evidence/reflection-person-20261207/pool-reuse/README.md) · [Earlier field dispatch trials](docs/evidence/reflection-person-20261207/field-lookup-empty/README.md)

   A static empty metadata map sped up construction but improved multiplexed
   throughput in only two of twelve pairs. Keep a populated clone-then-write
   case in future metadata work.
   [Metadata operations](https://github.com/mingley/pure-protobuf/actions/runs/44680572611/artifacts/14605045756) ·
   [Endpoint comparison](https://github.com/mingley/pure-protobuf/actions/runs/44680946805)
4. **Generate large schemas.** Time both the public descriptor-set API and
   the protoc plugin. Skipping a temporary request saved 1.9–3.3% CPU on
   two 1,000-message descriptor sets with two workers, but raised plugin CPU
   by 13% on source-heavy lean generation. Retain the 512-file, large and
   small controls, compare every output path and byte, and time downstream
   builds separately.
   [Generator samples](https://github.com/mingley/pure-protobuf/actions/runs/44677471464/artifacts/14603116892)

[Earlier allocation measurements](docs/benchmarks/devloop-preparation-20261118.md) ·
[Earlier runtime and generator checks](docs/evidence/safe-hotpaths-20261117/README.md)

### Handoff snapshot & remaining TODO queue

Two transport/framing optimization tracks just landed on `main` (dev-loop
measurements on macOS arm64 against `7caa502e` and `tonic 0.14.6`, not
dedicated-host leadership claims):

- **Track 1 — gRPC server & client hot-path trims (`pbrs-grpc`):** zero-alloc
  `Arc<[SubchannelRef]>` LB picker path (`lb/mod.rs`), lazy `ConnectInfo`
  request extensions (`lazy_ext.rs`, `request.rs`, `metadata.rs`), inline
  `HoldCancel` via `pin_project_lite`, elided unused `Instant::now()` calls,
  and per-RPC dispatch/drain trims (`server/{connection,drain,rpc}.rs`,
  `tonic_server.rs`, `tower_client.rs`, `client/{config_glue,streaming}.rs`).
- **Track 2 — Single-buffer gRPC framing, H2 chunk coalescing & pooled `flate2`
  compression (`pbrs` + `pbrs-grpc`):** `shared_bytes_len`,
  `prefers_slice_decode`, and `decode_payload_slice` across `src/{lazy,wire,rt,message,gen_support}.rs`
  and `src/codegen/{encode,messages,parse}.rs` (with regenerated
  `src/generated/*.rs`); single-buffer 5-byte gRPC frame + message encode,
  `OutBatch` stream coalescing, 1–8 MiB `FrameReader` staging, and H2 chunk
  coalescing (`pbrs-grpc/src/wire/*`, `pbrs-grpc/src/h2_backend/*`); and
  thread-local pooled `flate2::Compress`/`Decompress` engines in
  `pbrs-grpc/src/compression/{gzip,deflate}.rs` (`1.00` alloc per 1 KiB
  gzip/deflate round-trip).
- **Measured dev-loop deltas (`bench/devloop`):**
  - `tonic_transport.native_native.query.d4.v6.unary`: `139.02 µs -> 89.68 µs`
    (`-35.5%`; `1.50x` faster than `tonic` at `134.25 µs`).
  - `tonic_transport.native_native.query.d4.v6.server_stream`:
    `153.93 µs -> 113.82 µs` (`-26.1%`; `1.40x` faster than `tonic` at
    `159.67 µs`).
  - `rpc.pbrs.unary`: `141.56 µs -> 129.78 µs` (`-8.3%`), allocs `29.9 -> 20.9`
    (`-30.1%`) vs `rpc.tonic.unary` `158.98 µs` / `72.0` allocs.
  - `rpc.pbrs.server_stream`: `111.42 µs -> 102.85 µs` (`-7.7%`), allocs
    `47.9 -> 35.0` (`-27.0%`) vs `rpc.tonic.server_stream` `164.83 µs` / `84.0`
    allocs.
  - `rpc.pbrs.server_stream_compressed`: `871.78 µs -> 746.45 µs` (`-14.4%`),
    allocs `759.7 -> 241.9` (`-68.2%`), allocated bytes `21.2 MB -> 416 KB`
    (`-98.04%`, `51x` reduction).

#### Remaining TODOs (ordered execution plan)

1. **Track 3 — `pbrs` codec hot-path elimination (`PK-31`, `PK-32`, `PK-14`,
   `PK-27`, `PK-29`):**
   - **Generated string-key construction.** Default and ordered accessors now
     take owned Rust strings directly. At eight distinct 96-byte keys the default
     build-and-encode path took 542 ns versus 979 ns for Prost. At 64 keys it
     took 12.35 µs versus 10.96 µs. Large fresh-map insertion remains the priority.
     [CPU, allocation and retained capacity by case](docs/evidence/owned-map-keys-20261207/README.md)
   - **Owned `Map` O(N^2) insert (`src/map.rs`, `PK-31`):** `Map::insert` and
     `MapMut::insert_owned` linearly scan `entries.iter().rposition(...)` on
     every insert unless an index was already built by a read (`maps.n512.fresh_encode`
     is `1,064 µs` vs `prost` `75.8 µs`). Build `LastWinsIndex` lazily at
     `INDEX_THRESHOLD` (`16`), add an O(1) ascending-key append fast path on
     `LastWinsIndex::upsert`, and track `all_unique` for O(1) `len`/`iter`.
   - **Thin-pointer `Repeated<T>` & unboxed hot `optional` string/bytes
     (`src/repeated.rs`, `src/codegen/messages.rs`, `PK-32`):** replace
     double-allocated `Repeated<T>(Option<Box<Vec<T>>>)` (`2` heap allocs per
     non-empty repeated field) with a single-allocation thin-pointer header
     (`null == empty`, preserving `zeroed_message`, ZST/over-aligned safety,
     and `docs/unsafe-invariants.md` documentation + Miri coverage); replace
     `Option<Box<LazyStr>>` / `Option<Box<LazyBytes>>` on hot (`Dense`)
     `optional`/`oneof` fields with niche/sentinel `OptLazyStr`/`OptLazyBytes`
     while keeping boxed `ColdPlacement` on wide (`Sparse`) messages.
     The empty mutable-slice allocation is fixed. A full storage replacement
     must still preserve public mutable-`Vec` behavior, zero-copy `Vec`
     conversions, zeroed defaults, alignment and drop semantics.
   - **Packed encoding storage (`src/packed.rs`, `PK-14`):** both
     [decoded-slice borrowing candidates](docs/evidence/held-packed-borrow-20261117/README.md)
     remain held after warmed lookup regressions. Retain their cold-allocation
     gains and losses when evaluating the next design. The safe public
     `MEMCPY_SAFE` flag cannot authorize a generic unsafe cast; use concrete
     scalar implementations and keep checked byte lengths. The earlier inline
     varint-cache experiment also remains unshipped.
   - **Eager/inline submessage decode (`src/lazy.rs`, `src/codegen/parse.rs`,
     `PK-27`, `PK-29`):** bypass `LazyMsg<T>` `Wire::window` `Arc` clones and
     `MemoCell` double-buffering on `owned_decode` / `read_all` paths for
     recursive query trees and `Any`-bearing records.
2. **Track 4 — Non-xDS gRFC completion (`docs/grfc.md`, `GF-11`, `GF-12`,
   `CH-12`):**
   - Transport & security: `GF-11` RFC 9113 TLS 1.2 cipher blocklist
     (`GOAWAY(INADEQUATE_SECURITY)`), `A105` subchannel pool scaling, and
     `A97` JWT/Bearer call credentials (`XD-06c`).
   - Extensibility, fault & observability: `CH-12` (`A52`/`A110`) public
     `ResolverFactory` / `LbPolicyFactory` registries preserving zero-alloc
     built-in picks, `A33` fault injection filter, `A38` admin service bundle
     (channelz + CSDS), `GF-12` Tower layer parity, and remaining OTel/retry
     instruments (`A45`, `A72`, `A78`, `A79`, `A94`, `A96`, `A108`).
3. **Track 5 — xDS control plane & full 92/92 gRFC reconciliation (`XD-01`
   through `XD-12`, `GF-09`):**
   - Implement modular xDS bootstrap/ADS/LDS/RDS/CDS/EDS/LRS/CSDS plus HTTP
     filters including newly tracked `A93` (`ext_proc`, `A93-xds-ext-proc.md`),
     `A41` RBAC, `A33` fault injection, `A55`/`A60` session affinity, and
     reconcile all `92` `A`/`G` rows in [gRFC coverage](docs/grfc.md).
4. **Dedicated-host qualification (`SB-21`, `SB-24`, `SB-27`, `RX-09`, `SV-09`,
   `CL-08`):** re-run separate-process Linux CPU/p99/allocation/headroom
   campaigns before making any general or claim-grade superiority statement.

The [October 28 follow-up](docs/evidence/optimizations-20261028/README.md)
rejects the lazy enum, map iteration variants, generated-output move/shrink
and both borrowed-wire variants after measured regressions. Keep their raw
comparisons and source manifests. The selected transport counter and framing
repairs address correctness; their full RPC comparison retains losses and
does not establish a speed improvement. Ordinary iteration, collection, construction,
both message profiles and consumer build costs must accompany any next attempt.

Small and duplicate-heavy map iteration still loses to standard HashMap;
only five of the 42 selected warm-map rows beat it. Lazy deep full reads still lose
to Prost, while the owned profile has one near-parity parsing loss. Target
those full lifecycles alongside small release generation, large generated
output and downstream consumer build costs. The corrected completion timer
must be used for new CLI comparisons; older polling-wall results cannot
support a speed claim.

Streaming scheduling remains a separate priority: allocation reductions do
not establish lower endpoint CPU. The compressed-output follow-up leaves
upload-client, download-server and large-identity losses against tonic. The
initial framer-only change produced no RPC allocation win. C's identity
reservation was rejected: its 25.4% byte reduction came with about 50% higher
client CPU and 56% higher server CPU in longer confirmation. Keep the existing
identity growth policy while investigating alternatives. Concrete next steps:

- Closed uploads: [write_closed_upload](pbrs-grpc/src/client/streaming.rs)
  now coalesces compressed closed-upload frames into bounded 256 KiB slabs via
  `OutBatch::new_closed_upload` while preserving pre-send codec/budget error
  ordering. Re-run matched noisy, compressible, and mixed-size comparisons
  before claiming an endpoint CPU win.
- Downloads: [drain_to_wire](pbrs-grpc/src/server/drain.rs) now coordinates
  HTTP/2 send-buffer drain (`poll_send_drained`) before the next large
  compressed encode so workspace backing is reclaimed without unconditional
  yields or higher ledger caps. Re-run the full matched streaming matrix to
  measure the end-to-end throughput and CPU effect.
- Large identity input: [FrameReader](pbrs-grpc/src/wire/frame_reader.rs) now
  stages multi-chunk large identity payloads with bounded metadata and makes one
  exact contiguous copy after the full payload arrives without reserving from
  an untrusted length prefix, and `WireStream` drops decoder staging at
  terminal state. Confirm against the matched large-identity benchmark rows.

Keep large encode retention within the shared 16 MiB ledger and 4 MiB per
backing allocation. Scheduling and ownership changes must survive the full
matched lifecycle comparison, including small interactive streams.

The caller-worker prototype and small-map-cache prototype were rejected;
preserve their data rather than treating them as accepted optimizations.
The [explicit alloc-only profile](docs/guides/alloc-only.md) now has concrete
Cortex compilation and std-backed host consumers. Firmware execution, broader
target coverage and its performance remain unverified. Selected
[ordered maps](docs/guides/maps.md), [byte storage](docs/guides/bytes.md) and
[boxed children](docs/guides/codegen.md#box-selected-nested-fields) now have
compiled consumers; their documented boundaries still apply. Every component
gain must survive the full matched matrix.

The [allocation and generator follow-up](docs/evidence/efficiency-20261027/README.md)
removes MiniTable length-calculation buffers and repeated imported-path work.
Cold generator timing and peak-memory losses remain, and a dense parser lookup
was rejected after slowing every repeated-fragment pair.

The [message merging and gRPC costs record](docs/evidence/grpc-parity-and-costs-20261027/README.md)
adds final-tree required checks for dynamic and MiniTable messages, direct Tower
stream input, less frame copying and shared generator metadata. It keeps the
map-validation, codegen timing and endpoint losses alongside the improvements.

The [bounded encoding and streaming record](docs/evidence/grpc-encode-reuse-20261026/README.md)
adds 3,855 passing workspace tests, 448 allocation captures / 83,160 successful
RPCs and 180 counters-off CPU captures / 272,160 successful RPCs. Large compressed
streams reuse bounded plaintext storage and avoid compressed-output overshoot;
an early-response race is fixed. Allocation costs fall in the measured large
gzip cases. CPU remains mixed, noise traffic still allocates more than tonic,
and a 64-message identity client case regresses. Keep those losses in scope. The separate
[compatibility repair](docs/evidence/grpc-compatibility-fallback-20261026/README.md)
restores `dyn WireOut`, the default native MSRV profile and consumer gate checks.

Source `af00f348` fixes required-field checks after singular proto2 message merges.
Split child fields, same-case oneofs, maps, groups, MessageSet extensions, cold
fields and parallel generation have detecting controls. Affected consumer bindings
must be regenerated. The two affected bundled proto2 outputs are regenerated;
eleven other outputs are byte-identical. Required-reachable validation can now
allocate a temporary tree.

The [October 26 record](docs/evidence/grpc-required-merge-20261026/README.md) has
33 generated-consumer checks, 113 core checks, 44 runtime/kernel checks and three
official conformance runs, each passing 5,631 binary/JSON and 909 text cases.
Benchmark `eac85b04` adds checked zero/noise payloads for Prost TestService: five
unit checks, 24 positive captures / 48 RPCs and eight expected rejection controls
pass. These are correctness checks, not performance results.

The [compatibility follow-up](docs/evidence/grpc-compatibility-fallback-20261026/README.md)
records the hosted public-API, MSRV and shared-suite inventory failures and their
repairs. Full hosted CI remains separate from the recorded local checks.

The earlier runtime `933bf877` passes 3,840 all-feature workspace tests and 961
selected ASAN/leak tests. Its [dated record](docs/evidence/grpc-ownership-20261024/README.md)
also has 1,116 native/instruction captures / 29,700 successful RPCs; bulk,
shipping-build and tracing controls remain separate. Those results do not
qualify later source changes.

The [benchmarks](docs/benchmarks.md) identify the next costs. An earlier
1 KiB unary server comparison improves from 45 to 23.5 µs/RPC, with a fresh
tonic median of 32.5 µs/RPC. Broader concurrency, transport and latency
comparisons remain open. Earlier allocation measurements retain their own pins.
Four-message 1 MiB noise bidi still requests 35.53% more client bytes and
37.23% more server bytes than tonic/prost; zero-filled traffic now requests
13.50% / 14.39% fewer bytes. The 64 × 1 KiB identity pipeline client requests
2.98% more bytes than baseline. Earlier instruction counts and source regressions
retain their own pins in the [historical tables](docs/benchmarks/grpc-20261024.md).

| Work | Next result | Completion criterion |
|---|---|---|
| Unary-server CPU and scheduling | Extend the measured wake-coalescing improvement to broader workloads. | Five unary and pipeline server pairs improve, across 1,890,000 successful RPCs. Keep fresh controls, sibling fairness, cancellation, cooperative scheduling and all losing repeats; dedicated-host qualification remains open. |
| Identity/gzip bytes and bulk | Reduce remaining noise and small-pipeline costs. | Bounded reuse now has endpoint measurements across zero/noise and one/four/64-message streams. Custom contiguous codecs keep their original path. Preserve the remaining noise and 64-message identity-client losses. |
| QG-06: sustained resources | Run full exact-source general/deadline days on a host retained for at least 24 hours. | Both `933bf877` attempts are interrupted, not running. Deadline progress ends at 12.35 measured hours; general progress ends at 13,673 cancellation cycles without a final duration. Preserve finite limits, ownership and recovery. |
| Remaining backend destruction | Audit generic current-frame panic, queue-clear, reset and EOF owners beyond the repaired retired DATA frames. | Independent bounded controls before broader safety claims; no hidden work detached from resource ownership. |
| Remaining protobuf compatibility | Extend the cross-runtime corpus for groups, extensions, unknowns and the remaining upb kernel. | Keep split-field, oneof/map, recursion and malformed-wire controls; generated-code conformance does not prove every kernel path. |
| MiniTable parse cost | Reduce the measured cost of the group and unknown-field repair. | The 100-fragment non-group fixture rises about 5% with no allocation increase. Preserve unknowns, required fields, recursion and group framing; three attempted layout changes did not improve it. |
| PK-27, PK-29: owned read-all decode | Extend the explicit owned profile and investigate sparse lazy traversal without repeated validation. | Preserve required/merge/oneof/extensions/unknown/recursion semantics and retention. Keep full-read, partial-read and encode costs separate; default lazy storage is unchanged. |
| Handler isolation and SB-27 | Complete per-side shipping CPU, latency, throughput, entropy, field-access, overload and physical-network comparisons. | Keep inline/task handoff costs, sibling fairness, actual concurrency and all losing scopes. |
| CH-12, credentials and telemetry | Finish discovery/xDS, async OAuth2/JWT, typed extensions and remaining instruments. | Supported external consumers, bounded refresh/cancellation/labels and wire-compatible behavior. |
| Platforms and release | Complete required feature/platform/consumer profiles and dedicated-host headroom/statistics. | Exact-source release checks and claimed workload scopes pass. |

Both `933bf877` days and the earlier `7c02eb38` attempts are **interrupted**, with no terminal resource
outcome or application failure established. Preserved progress and the newer boot
indicate an environment discontinuity; the exit cause is unavailable. They are
not running and cannot qualify the current source. Fresh `933bf877` retry grants
are prepared but have not launched. Older `beb4ecd9` general/cache days passed
only their recorded source and scope. The [execution decision](docs/decisions/grpc-execution.md)
explains ownership and comparison boundaries; [the benchmark contract](docs/benchmark-contract.md)
sets performance requirements. Production readiness, full specification coverage
and broad superiority remain open.

<a id="dominance-program"></a>

## Workload comparisons

Goal: use less CPU, allocate less and complete calls faster than tonic/prost
across the defined workloads, for both client and server with prost and pbrs
messages. Measure each side and metric separately. The
[workload comparison plan](docs/plan/dominance/README.md) defines acceptance
criteria and assigns each recorded loss to a task card.
Start with SB-27 (after SB-26) and RX-10, then address the recorded losses: SV-09,
CL-08, CL-07, CL-09, PK-26, PK-27 and PK-29.

## Adoption program

Goal: teams on prost and tonic adopt pbrs one layer at a time, without
rewriting handlers, middleware or build pipelines, and get clearly lower CPU
and memory cost. The [adoption program](docs/plan/adoption/README.md) defines
targets, phases and cards. The original sequence started with SB-26 and the
P0 adoption cards. Use the [current audit](docs/gap-audit.md#start-the-next-task)
and `python3 scripts/plan-status.py --ready` for today's assignments.

### Findings that opened the program (2026-09-29)

An adoption evaluation against a production-shaped schema set and
tonic-based service stack filed these cards. Dev-loop evidence is in each
card's `notes`.

| Card | Priority | Finding |
|---|---|---|
| GN-10 | P0 | Fields named `default`, `clone` or `serialize` generate code that does not compile. |
| PK-26 | P0 | Message getters take a global mutex and hash a `TypeId` on every read of a present field. |
| PK-27 | P0 | Reading every field after decode costs 2-5x prost instructions on deep or `Any`-heavy messages. |
| TC-25 | P0 | TLS originally fixed the provider to graviola. TC-25 and TC-25a added and tested caller-owned rustls configuration. |
| GN-11 | P1 | Each generated file carries private well-known-type copies; `::pbrs::wkt` in the docs does not exist. |
| TC-26 | P1 | Services cannot mount in tonic-typed frameworks (`NamedService`, tonic connect-info types). |
| TC-27 | P1 | The original adapter covered unary only; all four shapes now have typed Tower adapters. Continue checking stream ownership and middleware lifetime semantics. |
| TC-28 | P1 | The config-only `codec_path` route from tonic-prost-build works but is untested and undocumented. |
| PK-28 | P2 | Serialized field order differs from prost, C++ and Go. |

In the same evaluation, prost messages on pbrs-grpc cost 5-7% fewer
instructions and up to 29% fewer allocated bytes per unary RPC than on
tonic. pbrs messages cost more CPU on either transport once handlers read
every field (PK-27).

## Work that should wait

- **Custom HTTP/2 engine:** H2-04 is blocked by the recorded no-go decision.
  H2-16 can revisit it after current-backend profiles demonstrate at least
  15% modeled gain on primary client/server cells or a concrete correctness
  blocker. Completing a design document does not satisfy that gate.
- **Runtime and kernel experiments:** `io_uring`, kernel TLS and new arenas
  need a measured bottleneck, a bounded experiment and their existing gates.
- **Broader compatibility:** the Rust frontend, complete upb replacement and
  xDS keep their own lanes. They can proceed with available ownership, but
  they do not substitute for proving the shipping transport is efficient.

## Working in parallel

Assign one owner to each changing module. In particular, SB-21 and SB-24
share benchmark code; RX-09 and resource work can share transport files;
GN-02/GN-03 share generated-code emission. Sequence those edits or split their
write sets explicitly. The [worker protocol](docs/plan/world-class/README.md#worker-protocol)
defines the handoff: source revision, hypothesis, checks, artifacts, reviewer
and remaining limits.

Use `mingley` for GitHub work and `michael.ingley@gmail.com` for commits.
Preserve unrelated local edits and use an isolated worktree when necessary.

## Promotion is a separate decision

[GR work packages](docs/ROADMAP.md) describe supported product profiles.
QL-03 is performance qualification, QL-04 is applicable official-suite
coverage, and QL-05 is API/support promotion. None is closed by this audit.
A release follows the [release policy](docs/RELEASE.md); a push to `main`
does not publish crates.
