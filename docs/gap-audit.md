# Performance and functional gap audit

**December 17, 2026** · The [1.5× target](benchmarks/README.md#target-coverage)
remains open for the Google kernel, generated Rust, reflection and both
gRPC endpoints. Prioritize the kernel and server, followed by the client.
Keep the independent Rust bindings and interoperability work in parallel.
The tables below give the measured losses, the next
experiment and the checks a change must pass.

<details>
<summary>Audit scope and earlier revisions</summary>

Use this page to choose the next contribution on `main`. The review covers the pure-Rust kernel for Google's generated messages, native pbrs bindings and reflection, the gRPC client and server, and the gates for shipping each profile. The source baseline is [13f0a89](https://github.com/mingley/pure-protobuf/tree/13f0a893a6d573fb51bfd6cea948993f6b647e85), reviewed December 8, 2026 UTC. The audit baseline followed the `6cccf5a` local crate rehearsal. The [release record](release-readiness.md#published-versions) identifies the three published archives. The December 10 updates cover DNS policy ordering, a generated UTF-8 string getter, and schedule validation for the four-reply benchmark. The December 11 checks cover selected `pick_first` payloads, live routing after a policy change, DNS startup recovery, the workspace dependency audit and the [fixed-server client comparison](evidence/grpc-client-four-reply-20261211/README.md). Each row links its replay. Performance observations below carry their own revision and host. The review checked both task registries, the 52 performance and correctness categories, the 69-case official interop register, upstream A/G proposals and the public SDKs. The codec and reflection summaries were replayed from saved measurements.

</details>

[**Latest performance tables**](benchmarks/README.md) · [Reproduce](benchmarks/running.md) · [Feature coverage](grfc.md)

## Start the next task

**Read this audit on current main, take the highest-priority eligible item that nobody is working on, reproduce it through the public entry point, and land one verified increment. Update the card and the evidence before handing off.**

1. Check `git rev-parse HEAD` against `git ls-remote origin refs/heads/main`. Inspect open PRs and issues, card owners and overlapping write paths. Queue status can outlive an agent session.
2. From the repository root run `python3 scripts/plan-status.py --ready`, then `python3 scripts/plan-status.py --card BM-03` (or another ID below). The card carries dependencies, write scope and acceptance criteria. Pick the next eligible row if a prerequisite or owner blocks one.
3. Start with the small control in the table. Record a failing case or a measured loss on the chosen revision, compare with the named peer, then change one behavior. A counterexample can also retire a proposed optimization. Record that outcome so the next agent can move on.
4. Run the affected consumer or peer, update the card evidence and the relevant matrix, and record the SHA, commands, tool versions, outcomes, omissions and remaining gate. Use the existing Quick job for routine changes. The [owner release procedure](RELEASE.md#cutting-a-release) covers signing and publishing. [Worker protocol](plan/world-class/README.md#worker-protocol) · [Current queue](../TODO.md) · [Evidence rules](benchmark-contract.md#product-performance-targets)

| Priority and card | First experiment | Completion evidence |
| --- | --- | --- |
| P0 · UK-07ai · kernel | [Each distinct 8 B clone](evidence/kernel-distinct-owners/README.md) still needs a separate buffer. For 1,024 values the allocator accounts for 84% of simulated instructions on glibc. [Grouped copies](evidence/kernel-neighbor-copies/README.md) helped adjacent pairs but distinct values still cost 27.41 µs against 6.57 µs in C upb. | Test independent short payload storage in an isolated prototype. Count retained memory through edit, transfer, clear, donor drop and fusion. Preserve ordinary headers, validate both allocators and repeat the full C comparison before shipping. |
| P0 · RX-10v · server response | [404 of 512 trailer-only writes](evidence/rx-10v/worker/README.md) during slow waits followed matching DATA immediately. Most writes served new calls. | Trace when trailers became ready relative to the preceding socket write. Keep wake and decode timestamps per stream, identical untraced repeats, one and eight slots and matched error and p99 limits. |
| P1 · CL-09p · client deadlines | In [over 91% of late admissions](evidence/cl-09p/lag/README.md) the sender was on time and all earlier offers had arrived. The handoff exceeded 16.6236 µs. | Time send completion and receive entry separately. Interleave all four start offsets on isolated CPUs. Compare RPC deadline policies only after the generator meets the limit. |
| P1 · PK-14 · packed output | [Sharing fixed-width runs](evidence/packed-fixed-shared/README.md) cut requested bytes in 20 of 80 cases. [Three cache layouts](evidence/sx-packed-replay/README.md) still lost on short edited IDs. | Isolate the remaining copy on large private slice and owned output. Compare cold encode to C upb separately. Preserve canonical output, shared input, unrelated uint64 and short edits as controls. |
| P1 · BM-03 / PK-14 / GN-02 · generated codec | [PK-04bp at `0df8133`](evidence/repeated-child-sibling-20261214/README.md#what-if-the-payload-ends-the-message) reduced requests from 49,488 to 528 bytes for five children before a final 4 KiB field. Prost requested 384. Checking for a final field added 3.6% more instructions on 5 + 16. Keep the current generator. | Run `python3 -B docs/evidence/repeated-child-sibling-20261214/compare.py --live` on committed code. Try reusing checked boundaries during the merge. Preserve [long-list edits](evidence/repeated-child-limit-20261214/README.md), [storage after clearing](evidence/repeated-child-clear-20261214/README.md) and [byte retention controls](evidence/detached-byte-runs-20261214/README.md). |
| P0 · PK-30 · default map entries | [PK-30a at `d514ac6`](decisions/map-entry-wire-parity.md) reproduces the four-byte gap at 8, 64 and 512 entries. The current RPC fixture changes two defaults and all three read checksums. Google protoc 35.1 decoded both representations identically and re-encoded all six examples from Prost to the pbrs bytes (PK-30b, `774022d`). | Run [`rpc-inventory --map-defaults`](../bench/devloop/adoption/README.md#compare-default-map-entries). Check the [negative-zero case](evidence/map-float-defaults/README.md) and review byte compatibility before changing either writer. Keep all 24 original RPC cells blocked until they qualify on the original values. |
| P0 · RX-10 · gRPC runtime scheduling | [SB-27o at `2cc5370`](../bench/stack-matrix/scenarios/README.md#check-scheduling-lag-before-comparing-timings) captured final generator CPU counters for seven dev-loop probes. All 5,002 calls completed. Every probe exceeded 10% lag and the host hid ancestor CPU quotas. The [earlier control](evidence/grpc-ready-admission/README.md#next-check-for-the-matrix) also found 29 of 72 RPC reports with excessive lag and no rejection or CPU flag. | Keep the [timer](evidence/grpc-driver-wakes/README.md) and [producer](evidence/rx-10d/README.md). On isolated cores with visible quotas, require verified spare generator CPU, equal admission counts and lag within budget before comparing rates. For four replies, [RX-10i](evidence/rx-10i/README.md) tied 851 delayed handlers to an exhausted Tokio task budget. Trace where the shared connection spends it and check fairness across connections. |
| P1 · FL-09 · bound retries across concurrent calls | At `7f3f938`, [GF-07i](service-config.md#two-uploads-and-recovery) covers two overlapping native uploads and one shared replay slot. With cancellation or expiry, five calls opened six attempts. The peer read 48 bytes of request DATA. After a success the next call retried once. [GF-07ah at `75e3754`](service-config.md#can-retry-throttling-delay-an-accepted-unary-reply) keeps a unary success credit when the task exhausts its poll budget. The next call reached the server twice instead of once. [GF-07ai at `fc63f03`](service-config.md#why-did-a-server-refusal-affect-another-method) prevents an extra attempt when a caller drops a logged refusal. [GF-07al at `c701097`](service-config.md#which-retry-policy-applies-to-calls-already-in-flight) checks both forced orders from `e21b202` and releases two or three unary replies together after a DNS policy update. With three calls, every retry the earlier failures used left one fewer attempt after recovery. The next failure reached the server [once on native and three times on pinned grpc-go](evidence/grpc-a6-throttle-20261207/README.md#what-changes-when-the-retry-budget-is-refreshed). | Check both clients against one server, capture previous-attempt headers and add a second official SDK. Track handler starts, peak in-flight attempts per call, total wire bytes and recovery times. Compare explicit pushback with ordinary jittered backoff using the same offered load. Keep [single-call peer controls](evidence/grpc-a6-closed-upload-replay-20261207/README.md#when-the-server-rejects-an-open-upload). |
| P1 · FL-09 · distinguish peer errors from local cancellation | [GF-07aa at `c7b6eca`](service-config.md#what-if-i-cancel-while-the-client-logs-a-response-message) preserves local cancellation during a valid response message on all four native RPC shapes. [After unary response headers](service-config.md#what-if-i-cancel-while-the-client-logs-a-trailer) a selected qualifying peer failure costs one token and never permits replay. Earlier controls cover [expiry](service-config.md#does-a-slow-logger-change-the-retry-budget) and direct refusals. | Run the [202 budget checks and call allocation comparison](evidence/grpc-message-cancel/README.md#check-the-next-call). [GF-07ab at `d5914f3`](evidence/grpc-message-cancel/decoder.md) checks cancellation during custom decoding across four shapes with a full or half-full retry budget. [GF-07ac at `3c60db6`](evidence/grpc-message-cancel/decoder.md#when-a-write-is-still-pending) covers 48 cases with an open sender and a blocked write. Both cancellation and a local decode error reset the upload. [GF-07ad at `889de44`](evidence/grpc-message-cancel/deadline.md) keeps saved trailers readable after expiry. A message with an unread final status can still time out. [GF-07ae at `f980f45`](evidence/grpc-message-cancel/deadline.md#when-the-response-ends-in-the-initial-headers) keeps a trailers-only OK accepted before expiry and credits it once. Next use one peer to hold or release final trailers during a slow decoder. Compare native, grpc-go and grpcio reads on both sides of the deadline and check the next call’s retry budget. |
| P1 · GF-04 / FL-09 · A16 retry logging | [Sequential retries](evidence/grpc-a16-retry-20261212/README.md) and [hedges](evidence/grpc-a16-hedge-20261212/README.md) log one client request. [Live upload cancellation](evidence/grpc-a16-live-cancel-20261212/README.md#after-the-first-bidi-reply) at `0b27a78` covers both upload shapes before headers and bidi after the first reply. Native local cancellation logs `Cancel` while a peer `CANCELLED` logs `ServerTrailer`. An immediate Go read can log a trailer after local cancellation. [GF-07aj](evidence/grpc-message-cancel/README.md#when-trailers-cross-an-upload-reset) found that a selected trailer can follow `Cancel`. [GF-07ak on `112b5fc`](evidence/grpc-message-cancel/README.md#when-the-reset-falls-between-trailer-frames) checked 288 split-trailer cases. A reset between HEADERS and CONTINUATION produced no partial peer metadata, `ServerTrailer` or retry budget change. | Run `cargo test --locked -p pbrs-grpc --test streaming_final_status sender_logging`. Compare a pinned grpc-go client on the same peer with single and split trailers. Check the caller result, binary log and next call's retry headers. Keep the [open and buffered controls](evidence/grpc-message-cancel/README.md#when-final-trailers-arrive-before-the-first-read) and distinguish the bytes received before reset. |
| P1 · FL-09 · account for single-send requests | [GF-07k](evidence/grpc-replay-throttle-20261212/README.md) showed one send above the replay cap. [GF-07am at `e09070d`](evidence/grpc-replay-throttle-20261212/README.md#overlapping-a-large-and-a-small-call) overlapped a large unary or server-streaming request with a small unary. After a qualifying large rejection, the next failing probe reached two handlers with native and three with grpc-go and grpcio. All saw two with room to replay, three on local rejection and two on the recovery probe. | Check the [overlapping large and small requests](evidence/grpc-replay-throttle-20261212/README.md#overlapping-a-large-and-a-small-call) after any replay-limit change. Keep local rejection separate from a failure reported by the server. |
| P1 · FL-09 · retries during an outage | [GF-07an](evidence/grpc-outage-retry/README.md) synchronized four waves of eight calls. [GF-07ao at `2efbe3b`](evidence/grpc-outage-load/README.md) kept offering calls during recovery. Native, grpc-go and grpcio each sent 39 outage attempts on one channel and 46 on two. With two channels, the first two recovery probes lost their retries. Launch lag disqualifies a matched-rate comparison. | Start with `cargo test --locked -p pbrs-grpc --test rpc connection_pool_spreads_when_peer_stream_cap_is_low`. Compare one configured channel with a two-connection pool against two independent channels at the same peer stream limit. Record retries and expiries before a stream opens. Recheck the launch limits. |
| Decision / qualification · UK-02, CG-14b, QL-04, QG-06, SB-15, SB-22 | Use the narrower evidence below before changing descriptors, choosing enum wire policy, promoting a profile or allocating a dedicated host. | Each decision has a named consumer, independent oracle, applicable scope and recorded acceptance. The operator gates and existing claims are visible in the [plan](plan/world-class/tasks.json) and [promotion matrix](ROADMAP.md#product-scope-and-promotion). |

The two plan files are authoritative for live ownership. These rows order the work by user impact, strength of the counterexample and cost of obtaining a discriminating result. A card marked `done` may have delivered an adapter, a design or a harness. Product coverage below refers to the behavior that actually passed.

## Targets and coverage

[Replay the target table](benchmarks/running.md) with
`python3 -B docs/benchmarks/targets.py --overview`. Use `--cases` to
rank the gaps. The survey uses `754d694` for Prost and the latest
same-codec transport results use `a1ee165`.

| Surface | Product target | Current standing |
| --- | --- | --- |
| Google-generated protobuf wire kernel | At least 1.5× direct C upb and 1.5× generated C++ for every applicable equivalent operation. | Only [5/57 parses and 10/57 clones](evidence/kernel-neighbor-copies/pairs.md) reached 1.5× C in every pair. Simple known fields still miss. Some official API and field semantics still differ. |
| Native Rust bindings | At least 1.5× Prost per generated operation, with native descriptors and reflection. Compare dynamic operations with `prost-reflect`. | At `754d694`, [33 of 140 comparisons](benchmarks/README.md#target-coverage) reached 1.5× in all three processes. Twelve reached 2× and seven reached 3×. Prost won 60, including 23 construction cases. A separate [fixed32 study](evidence/packed-fixed-shared/README.md) reached 1.5× in all 80 cases. Several generated schema shapes and migration APIs are incomplete. |
| Native gRPC client **and** server | Each endpoint sustains at least 1.5× Tonic's successful throughput at the same tail/error budget and at most two thirds of its p50 and p99 at the same offered load. | In the [same-codec comparison](evidence/grpc-endpoints-20261216/README.md), 0/8 client and 0/8 server workloads reached 1.5× throughput on every repeat. The streaming server has measured losses. Production/parity and independent-host comparisons remain open. |

In the tables, **tested** means a named consumer or peer passed the stated scope. **Partial** means a subset has evidence. **Missing** means there is a source-level absence or a concrete counterexample. **Unmeasured** covers a comparison without qualifying evidence. **Boundary** records an explicit product or upstream scope decision. A skipped case or absent artifact remains visible. The dated references distinguish an executed observation from source inspection.

## SX benchmark coverage

[Replay the Rust comparisons](../bench/sx/README.md) before changing
the runtime. [SX's pinned benchmark](https://git.swipelab.com/sx/sx/src/commit/a120d8b1b4f27cb8e48ce96fc52770d29e4b3e1e/bench/BENCH-GRPC.md)
scores 50 cases by their best competitor. The goal is to lead each case,
with the 1.5× minimum and 2× and 3× stretch goals tracked separately for Prost and Tonic. All current
measurements are local dev-loop data.

| SX cases | Evidence | Next test |
| --- | --- | --- |
| 10 codec | **Partial.** [`853f2df`](evidence/sx-child-windows/README.md#standard-sx-results) led Prost 0.14.6 in 60/60 pairs on reconstructed inputs. Six of ten cases reached 1.5× in every repeat. Of 60 pairs, 42 reached 1.5× and 17 reached 3×. Only Numbers decode and encode did so by median in both orders. Large decode was closest at 1.10–1.18×. | [PK-33q](evidence/sx-inline-strings/README.md) brought shared Nested full reads to 1.03× Prost. Measure child allocations and borrowed forwarding next. Keep [split runs](evidence/sx-count-read/README.md#which-results-repeated) and [long string writes](evidence/sx-strings-runs/screen/README.md#what-changed-for-writes) in scope. SB-34b needs pinned SX, upb, C++ and Go on one host. |
| 16 server | **Partial.** [SB-34a at `3f13d5a`](evidence/sx-server/README.md) covers eight one-core workloads against Tonic 0.14.9. Across both loads, 3/8 cases reached 1.5× in every repeat. At 128 in flight, paired median throughput led by 1.54–2.66×. None reached 2× in all three repeats. Single-flight TLS streaming trails. | [RX-13](evidence/sx-frame-growth/reserve/README.md) traced both reserves. Reclaiming only for incomplete frames [raised saturated plaintext p99](evidence/sx-frame-growth/reserve/live/README.md) in all four pairs. Keep the original policy and retry at matched load. Repeat latency losses in both server orders. [The six-server reporter](../bench/sx/README.md#score-all-six-servers) accepts upstream records and requires a complete fresh grid. SB-34b needs one and four cores against all peers with independent load cores. |
| 24 client | **Partial.** On [Tonic](evidence/sx-client/README.md), `c360bdf` led Tonic in 7/8 paired medians and raw h2 in 3/8. [RX-10e](evidence/sx-client-stream/README.md) split six additional single-stream pairs evenly. With [grpc-go as server](evidence/sx-client-go/README.md), `d4465f7` led Tonic in 7/8 paired medians (15/24 pairs) and raw h2 in 3/8 paired medians. No case on either server reached 1.5× throughput in every repeat. [SB-34j](benchmarks/running.md#find-the-largest-gaps) found lower client CPU than raw h2 in 6/24 Tonic-server pairs and 7/24 grpc-go pairs. [CL-09h](evidence/cl-09h/README.md) adds 12/16 throughput wins against Tonic on unary at `071d571`. [CL-09i](evidence/cl-09i/README.md) recorded 16/16 at `af77c38` with three server cores and one client core. [The report](benchmarks/targets.py) scores each run independently. | RX-10. Instrument client and server wake-to-run time on isolated cores. Repeat the same revision across both servers and require load-generator headroom. SB-34c still needs the eight C++ callback cases, the native SX client and the standard load-generator layout. |

SB-34d tracks independent verification and one upstream submission
after reproducible wins. A close result or a comparison between machines
does not establish a win.

## Google-generated protobuf kernel

| Scope | Result at the audited pins | Work remaining |
| --- | --- | --- |
| Native conformance test program | [QG-21](evidence/repeated-scalar-copy-20261212/README.md#conformance-with-a-partial-sdk) fixed missing Editions descriptors with partial SDKs. At [`d8f0a51`](evidence/kernel-neighbor-copies/native.json), the v35.1 runner passed all 6,540 cases on both required passes and the recommended pass. | Keep partial and complete SDK controls. Coverage stops at Edition 2023. The Google-generated program has a separate result below. |
| Original Google conformance | [UK-12a recheck at `941864b`](evidence/kernel-indexed-set/held/README.md#conformance) runs the unmodified v35.1 Rust program. The kernel matched official Rust/C-upb on all 6,540 response categories, including skips. Required binary/JSON had 2,834 successes and 2,796 skips. All 909 text cases were skipped. Recommended enforcement failed on an Edition 2023 string extension. | Run `bash scripts/conformance.sh --testee rust-out`. UK-08/UK-12 need generated extension registration and typed decode. The [C control](evidence/kernel-google-conformance-20261207/README.md) rejects the invalid string with its descriptor registered. Keep skips, recommended failures and native conformance separate. |
| Per-field UTF-8 policy | **Tested for 35.1.** [UK-06a at `33901a6`](evidence/kernel-utf8-20261207/field-policy/README.md) matches Google Rust and C upb on 54/54 wires and 72/72 field decisions. Mixed string verification now travels with the field. Uniform string links stay null. | Keep same-address reconstruction, opposite map policies and external struct literals in the compatibility gate. Extend to newer generator pins before widening the support claim. |
| Public API and release alignment | **Partial.** The archive and Google passed eight generated copy cases, including five previously broken cases. At `48df038`, the same v36.2 Google-generated string getter passed against both runtimes, including borrowing and malformed input. At `d8bc778`, [repeated-message iteration](upb.md#editing-repeated-messages) passed three original v36.2 tests and five additional cases on both runtimes. At `522198e`, [map membership](upb.md#checking-whether-a-map-has-a-key) passed Google’s integer test and two consumer tests on both runtimes. A missing key and a key set to zero now give different `contains_key` results. The local compatibility shim identifies as `protobuf 4.34.0-release` and the gencode version assertion has an empty body. Google requires an exact runtime/gencode match for Rust. | UK-11/UK-14/UK-19. Test ordinary applications with pinned compiler, generated sources, actual crate names and runtime versions. The v35.1 shared suite has Cargo adaptations. Keep original and adapted results distinct, and refresh ABI observations for v36.2. [Generated string getter](upb.md#reading-a-generated-string-as-utf-8) · [Copy controls](evidence/kernel-default-view-copy-20261207/README.md) · [Kernel compatibility](upb.md) · [Shim manifest](../grpc_remap/protobuf-shim/Cargo.toml) · [Version guard](../src/internal.rs) · [Google's runtime policy](https://protobuf.dev/support/cross-version-runtime-guarantee/#c-and-rust-specific-guarantees) · [Google release](https://github.com/protocolbuffers/protobuf/releases/tag/v36.2) |
| [Empty root storage](evidence/kernel-packed-decode/empty-root/README.md) | UK-07m on `1929fd8` held the deferred slot trial. Heap requests fell from four to two on empty input. A single scalar needed 3.3% more instructions. | Keep the raw layout contract. Compare storage on empty, scalar and packed roots before another direct C upb run. |
| [Packed int64s](evidence/kernel-packed-decode/short-tail/README.md) | UK-07p at `a1d77f9` saved six allocation requests on 256 one-byte values. Median CPU reached 1.42× C. With −1 first, eleven values took 161 ns vs C’s 75 ns. None of 672 pairs reached 2×. | Profile the initial allocation on short runs and growth when the wide value occurs in the middle. Keep the 120 mixed-width values, splits, partial merges and signed boundaries as controls. |
| Packed parse | [UK-07ah · `627a9bd`](evidence/kernel-neighbor-copies/table.md) reached 2.37× C upb on 256 booleans, 0.39× on fixed32, 0.45× on fixed64 and 0.69× on the mixed input. [UK-07v](evidence/kernel-packed-decode/groups/README.md) lost mixed CPU time on both cores despite fewer instructions. | Separate the cost of expanding tagged elements from arena setup and drop. Preserve malformed merge prefixes, split inputs and the published array layout. |
| Packed writes | [UK-07t](evidence/kernel-packed-writes/varints/README.md) removed the temporary vector. At [`962a30f`](evidence/kernel-packed-writes/int64-size/README.md), 120 int64s took 297 ns vs 341 in C upb. C upb won 47/48 mixed pairs in the main run. Including the clean replay, booleans cleared 1.5× in 46/48 pairs. None cleared every pair. | Six requests and 31,907 bytes remain for a 9,512-byte mixed output. A [single reservation](evidence/kernel-packed-writes/varints/README.md#controls-and-decision) cut the six allocations to two but added 27% instructions on a small message. Target mixed writes without another full sizing pass. |
| Packed size queries | [UK-07u · `962a30f`](evidence/kernel-packed-writes/int64-size/README.md#size-without-writing) cut CPU for 120 packed int64s from 204 to 131 ns vs `b4c4ea1`. Moving the loop out of the fixed-width path avoided the first trial’s mixed-field slowdown. | Check uint64, ZigZag and enum lists on real generated schemas. Keep both builds, both size timers and suffix controls. The C upb comparison covers serialization. |
| [Indexed set](evidence/kernel-indexed-set/README.md) | UK-07n at `6c5f9b2` changed a single slot in place. First of 256 fixed64 fell from 101.25 to 3.55 ns. Typed C took 1.63 ns. No pair reached 2× C in 13 cases. | Profile byte-header cleanup separately. Retain bounds and ownership checks. |
| [Mutable views](evidence/kernel-indexed-set/held/README.md) | UK-07o at `941864b` resolved primitive writes before enum conversion. Cycling through 256 fixed64 values took 2.00 ns with a held view and 3.24 ns with a fresh one. Checked C took 1.39 and 1.73 ns. Zero of four cases reached 2× C in every pair. | Compare a loop with the view and setter in one function against this opaque-view caller. Check other element types and retain the 25 adjacent controls. |
| [Repeated bytes and strings](evidence/kernel-neighbor-copies/table.md) | Parsing 1,024 eight-byte draws from 32 labels reached 2.00× C at the median. All distinct reached 0.46× and every eighth empty reached 0.51×. | Improve independent buffers while keeping exact byte matches, UTF-8, malformed prefixes and slot edits. Verify both allocators and stack use. |
| [Deep clone](evidence/kernel-neighbor-copies/README.md) | At `627a9bd` adjacent pairs fell from 19.04 to 17.49 µs on glibc and from 13.13 to 10.97 µs on jemalloc. C upb took 6.54 and 6.72 µs. The 32-label case reached 1.58× C but cleared 1.5× in only 43/48 pairs. | Keep [all changes in qualification](evidence/kernel-neighbor-copies/pairs.md#which-cases-changed-qualification) visible. Repeat both generations, 94 offsets, 669 additional inputs, empty, short, cyclic and transfer controls. A second host is pending. |
| Wire lifetime and CPU | **Measured loss.** One dense parse/read/drop took 283 ns in Rust, 126 ns in C upb and 139 ns in generated C++. The corresponding Rust baseline was 502 ns. In the unknown-heavy fixture, direct C time divided by Rust time reached 1.08× for 32 unknown varints in two captures, but Rust lost at smaller counts. Five clone shapes missed 1.5×. | UK-13/SB-15. Measure fresh and repeated encode, decode, full reads, merge, size and retained bytes on TestAllTypes, GoogleMessage1/2, OTLP and Envoy. Start with one populated typical message. Match arenas, reuse, output capacity and getter work. Keep generated C++ and dynamic C++ separate. [Dense parse](evidence/kernel-upb-lifecycle-20261207/dense-prefix/README.md) · [Unknowns](evidence/kernel-upb-lifecycle-20261207/unknown-first/README.md) · [Clone](evidence/kernel-clone-20261207/README.md) · [Reuse and retention](evidence/kernel-upb-lifecycle-20261207/message-reuse/README.md) |

## Native Rust bindings, reflection and code generation

| Scope | Result at the audited pins | Work remaining |
| --- | --- | --- |
| Binary, JSON and text semantics | **Tested through Edition 2023.** Each of two required runs and one recommended run passed 5,631 binary/JSON and 909 text cases on the native archive. Edition 2024 covers selected imports and singular closed enums. [GN-15a](evidence/typed-varint-extensions-20261213/README.md), [GN-15b](evidence/typed-float-extensions-20261213/README.md) and [GN-15c at `e85ae06`](evidence/typed-integer-extensions-20261213/README.md) cover [13 singular same-file extension types](guides/codegen.md#read-and-write-typed-extensions). C++ and both Python backends agree on the six new integer encodings across defaults and extrema. C++ and upb differ on some raw floating-point descriptor defaults. Generated repeated/map CLOSED enums are rejected. | Extend the generated consumer to read, edit and reserialize packed/expanded enums and closed-enum maps, including duplicate value tags and wide unknown values. Record discrepancies between C++ and Python/upb. For CG-14b, use the [tag 801 reflection exchange](evidence/reflection-packed-20261213/README.md#check-the-repeated-extension) as a control. The plugin still rejects `repeated_i32_extension`. Check generated edits of those seven inputs, including unknown retention and empty runs. Strings, bytes, enums, messages, groups, cross-file and view access remain open. Keep generation and dynamic reflection verdicts separate. [Edition contract](edition-2024.md) · [Cross-reader fixture](../tests/fixtures/edition2024/README.md) |
| Descriptors and reflection | **Tested** for loading, dynamic reads, edits and serialization. [PK-18b at `134154b`](evidence/descriptor-source-20261212/README.md) cut fresh-load instructions 16–38% vs prior pbrs, holding cached bytes flat (dev-loop). No fresh load reached 3× `prost-reflect`. Both Google source-rich fixtures lost on CPU, p50 and p99. Requested bytes were higher on all six. [PK-18a](evidence/descriptor-cache-20261212/README.md) improved repeat lookups 4.83–5.66× vs earlier pbrs. [Pooled Person](evidence/reflection-person-20261207/pool-reuse/README.md) reads took 311 vs 304 ns and 824 vs 728 bytes. Edit/encode took 418 vs 731 ns. A standalone read took 502 ns. | PK-18. Recheck the 1.7% Person cache-hit timing loss with source info. Profile packed path and span allocations separately from field resolution, preserving mixed encodings and retained size. Test loading, reload and reuse on OTLP/Envoy schemas with imports, extensions and JSON/text. [Using descriptors](guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors) · [Source locations](guides/codegen.md#find-the-source-of-a-field) |
| Non-minimal field tags | **Tested for 33 inputs.** [PK-04j at `28f0cbf`](evidence/bounded-tags-20261212/README.md) aligns generated and dynamic parsers with C++ on all 33 parse results and output bytes. Eleven newly accepted cases include typed extensions. Direct upb agrees on acceptance but can retain different unknown bytes. | [Replay all seven paths](evidence/bounded-tags-20261212/README.md#compare-against-google-and-prost) before changing tag handling. Extend coverage to nested lazy messages and map-entry parsing. Keep invalid fifth-byte overflow and six-byte key rejection. |
| Writing reflected repeated and nested fields | [Reuse a buffer for flags](evidence/reflection-bool-write/README.md), [check a size limit](evidence/reflection-bool-length/README.md) or [select packed or expanded output](evidence/reflection-fixed-fresh/README.md). [PK-18t on `00ebee4`](evidence/reflection-bool-write/README.md#why-keep-the-existing-writer) kept the runtime unchanged. It reached 3× `prost-reflect` on **25/52** fresh writes, **42/52** reused writes and **18/52** size queries across both baseline invocations, builds and orders (dev-loop). The eight-flag trial cleared 3× for both flag writes but slowed empty sizing and reused integer and double writes. | Explain the three reordered losses before retrying the writer. |
| Reading reflected repeated fields | [PK-18w at `421fa3b`](evidence/reflection-packed-growth/README.md) reduced CPU per 256 fixed32 values from 3,715 to 3,031 ns vs. 4,153 ns for prost-reflect. Requests fell from nine to three. | [Compare mixed input widths, short reads and tail latency](evidence/reflection-empty-read/README.md#all-17-inputs) with the same consumer. |
| Empty and short reflected reads | [PK-18x at `6c7f2a9`](evidence/reflection-empty-read/README.md) cut CPU per empty input from 49 to 26 ns vs. 17 ns for prost-reflect. One ID fell from 106 to 86 ns vs. 102 ns. The first cached type skips the lock. The second still uses the map. | [Compare one and four readers](evidence/reflection-short-read/README.md#four-readers) using one shared pool. |
| Sharing a descriptor pool | [PK-18y at `f8794ca`](evidence/reflection-short-read/README.md) reduced four-reader CPU in 16 of 20 cases across both runs. One ID across eight types took 249 and 257 ns vs. 245 and 248 ns for prost-reflect. The second type still goes through the shared map. | [Separate lookup from ownership costs](evidence/reflection-shared-cache/README.md#what-the-readers-share). |
| Later types and sparse pools | [PK-18z](evidence/reflection-shared-cache/README.md) sped up the second warmed type. [PK-18aa at `a301177`](evidence/reflection-large-pool/README.md) measured 21.7 MB vs. 8.3 MB for prost-reflect when loading 4,096 one-field types. An ordered index added 2.9% more instructions on random reads. | [Compare real schemas and distinguish the initial load from the cache](evidence/reflection-field-maps/README.md#first-load-drop-and-reload). |
| Field lookup by name and number | [PK-18ab](evidence/reflection-field-maps/README.md) kept the public maps because sorted slices slowed JSON name lookups. [PK-18ac at `6adfc05`](evidence/reflection-name-misses/README.md) cut a lowercase miss from two allocations to zero. It used 414 vs. 1,032 instructions on Channelz. Successful lookups showed mixed timings. | [PK-18ad](evidence/reflection-json-names/README.md#where-the-time-goes) confirmed faster lowercase misses on both CPU placements. Keep successful alias, uppercase and nested reads as controls. |
| Dynamic JSON with unknown fields | [PK-16d](evidence/reflection-json-misses/README.md) traced 47% of instructions to name lookup for 16 ignored integers. Skipping out-of-range names cut CPU by 35% but made an escaped known field 8% slower in focused checks. The trial and [PK-16c](evidence/reflection-json-keys/README.md) stay out of production. | Isolate the escaped-name slowdown in the compiled reader. Test interior misses and qualified names after ignored keys, both map orders, duplicates and standalone parsing. |
| Mixed packed and unpacked integers | **Partial.** [PK-04h at `18d81da`](evidence/packed-unpacked-20261212/README.md) checks ten inputs against Prost, protoc and Python upb. All accepted both mixed orders. PK-04j resolved the two tag differences. Both allocation experiments saved 4,096 requested bytes when reading 256 mixed IDs. Both slowed other cases and stayed out of the generator. | Run [the shared fixture](evidence/packed-unpacked-20261212/README.md#check-compatibility), then [isolate the unpacked path](evidence/packed-unpacked-20261212/README.md#next-experiment) and retain the 1% guard on packed controls. |
| [Shared fixed-width fields](evidence/packed-fixed-shared/README.md) | PK-14ab at `d8f0a51` cut parsing and summing 64 KiB of shared fixed32 from 4.22 to 2.93 µs of CPU against 22.05 µs in Prost 0.14.4. Editing the last value and writing requested 65,640 B instead of 131,192 B. | A small logical frame can pin a larger allocation. Measure retention under concurrent reads. Time the other five fixed-width types and keep slice and split controls. |
| Split packed fields | **Partial.** [PK-14m](evidence/packed-wire-merge-20261212/README.md) reduced parse requests from 20 to 5 for 256 fixed32 values in eight runs. [PK-14n](benchmarks.md#forward-a-packed-field) also avoids allocating when sizing and writing them into a reusable buffer on little-endian targets. [PK-04n](benchmarks.md#read-packed-integers-from-a-complete-message) reduced allocation requests from 12 to 5 on 16 mixed int64s in eight runs in `Ids`. This still reached only 0.53–0.54× Prost. Both Rust entry points matched protoc on [nested and truncated runs](evidence/packed-varint-merge-20261212/README.md#nested-messages). | Run `cargo test --locked -p pbrs --test repeated_storage split_` and `cargo test --locked -p pbrs --test runtime packed_varint`. Extend [the timing comparison](evidence/packed-fixed-view-20261212/README.md#replay) to uneven runs and 64-bit fixed values. Keep negative int64, [isolated unpacked ID](evidence/packed-unpacked-20261212/README.md) and cached-read controls. |
| Packed integer fields | **Mixed.** [Overlapping windows and field reuse](evidence/packed-validate-20261212/README.md#comparison-with-prost) reached median 3× in two full reads, one-byte and sequential IDs. Five- to nine-byte values reached 7.48–7.53× Prost for parse and 0.78–0.79× for a full read. [PK-04o](evidence/packed-wide-payload-20261212/README.md) reached 1.13× Prost for the full read in an experiment. Three split-field losses kept it out. [PK-04f](evidence/packed-reserve-20261211/README.md) ruled out four reserve changes. [PK-04z](evidence/packed-mask-20261213/README.md) added a [generated storage regression at `cdd87b7`](../tests/repeated_storage.rs). The last two pushes can hide a 72-byte first-read loss. | [Check tenth bytes](evidence/packed-ten-byte-20261212/README.md#compatibility) with `bash docs/evidence/packed-ten-byte-20261212/peer.sh`. pbrs and Prost reject overflow. C++ protoc 35.1 and Python upb 7.35.1 truncate the excess bit. [Pick a wire type for new signed deltas](benchmarks.md#choose-a-packed-integer-type-for-signed-deltas). Recheck the [first read](evidence/packed-boundaries-20261211/README.md) on Arm and retain the [setter controls](evidence/packed-construction-20261211/README.md). |
| [Generated string setters](evidence/owned-string-inputs/README.md) | PK-32r at `e4daeed` saved one allocation on long exact-size boxed and owned `Cow` inputs. The 80-byte box used 13.63 ns vs 22.29 before and 11.00 for Prost. None of the 24 comparable cases cleared 2× in every pair. | Check the 5.8% CPU increase at the 26-byte borrowed boundary with a second caller. Separate setter cost from dropping and reading a prebuilt `String`. Preserve inline storage and release excess capacity. |
| [Owned output for small messages](evidence/typed-serialize-20261216/empty/README.md) | PK-32q at `850f38e` reduced first empty encode from 9.12 to 1.71 ns, still behind Prost at 0.69 ns. ID 7 took 18.66 vs 9.52 ns. A [two-byte reservation](evidence/typed-serialize-20261216/empty/README.md#would-reserving-at-least-two-bytes-help-short-integers) saved no instructions. None of 14 cases sustained 2×. Empty construction rose from 0.30 to 0.56 ns, a gap absent with both binaries linked at 64-byte function alignment. | Trace the 3.2% higher CPU on an immediate read after an 80-byte name. Separate slice consumption from moving the vector. Retain both controls, cold defaults, edited IDs and caller-owned output. |
| [SX Large clones](evidence/sx-packed-mutation/README.md) | `384891a` reached 1.416× and 1.419× Prost CPU for the isolated edited write. Clone, append, write and drop reached 0.982× for a slice and 0.969× for shared input. The [held experiment](evidence/sx-packed-write-traffic/README.md) reached 0.995× and 0.999× with 5,075 requests vs 4,004. | Reduce first-use cache allocations without adding a cached-write regression. Preserve [read-only behavior](evidence/sx-packed-edit/README.md), owner release and Send-only elements. |
| [Two packed runs of eight IDs](evidence/packed-short-20261216/README.md) | PK-14t held two first-merge reservations. Both saved two requests and 96 B but still trailed Prost. First-write or read CPU rose by 3.32–5.05% in controls. | Isolate first merge in a separate generated consumer, include shared input and check unchanged code layout. |
| [First write of packed IDs](evidence/packed-first-write-20261216/README.md) | PK-14s at `68e6b13` brought 16 IDs from 85.23 to 79.12 ns vs 77.39 ns for Prost. Nine IDs still take 73.33 vs 52.75 ns. All 23 longer controls stayed within 1% of the prior CPU cost or improved. | Measure the first write into reused output. Separate setter and output growth from the encoded cache and check capacity at width transitions. |
| [Building packed fields](evidence/packed-push-20261216/README.md) | PK-14q reduced first-push CPU by 12%, still 24.10 vs 20.11 ns for Prost. [PK-14p](evidence/packed-setter-20261216/README.md) reduced 16-ID construction from 45.23 to 31.82 ns. [PK-14r](evidence/packed-inline-20261216/README.md) held inlining. It saved 26% on default 16-ID construction but added 3.80% to parsing in that application and 4.43% in a second build. Isolated parser binaries matched byte for byte. | Separate field and vector allocation costs. Keep construction, runtime counts, refill and parse controls together on both feature sets. The 140-case survey remains independent. |
| [Building nested messages](evidence/child-setters/README.md) | PK-19j at `8c5b24b` reduced depth-four and depth-eight build CPU about 33%. Prost still leads by about 3×. | Separate first child allocation from replacement, verify recursive stack bounds and compare equal output on both runtimes. |
| [Shared SX Nested](evidence/sx-inline-strings/README.md) | PK-33q at `f85ece5` removed ten temporary views. Shared full-read p50 fell from 861.5 to 671 ns vs Prost’s 691 ns. With shared and slice inputs for Nested and Large, [0/24 p50 pairs](benchmarks/README.md#sx-workloads) reached 2×. | Profile the remaining 15 requests and 2,104 bytes vs 13 and 664 for Prost. Retain split merges, longer labels, sparse slice forwarding and Large controls. |
| [Reading SX children](evidence/sx-record-read/README.md) | PK-33p held on `c1637bc`. Removing 1,000 windows saved 2.13% of shared-read instructions but slowed slice forwarding in two screens. | Profile the borrowed forwarding path before changing the generator again. |
| [Merging varints from bytes](evidence/varint-merge-20261213/README.md) | **Partial.** PK-19b at `8a86818` removed repeated checks on the first two bytes. In paired dev-loop runs all ten single-ID widths led Prost on process CPU. None reached 3×. The previous four-byte ID loss moved to 1.04–1.07×. Encoding it into a reused buffer and merging still lost at 0.88×. The empty buffer control slowed. | PK-19 / BM-03. Replay `bash docs/evidence/varint-merge-20261213/replay.sh`. See the PK-19c comparison below for encoding and merging varying IDs. Both pbrs pins agreed with Prost on 572 cases. [Google Rust/upb, C++ protoc and Python upb accepted 252 overflows](evidence/varint-merge-20261213/README.md#do-the-decoders-agree) that pbrs and Prost rejected. Keep this policy difference explicit in compatibility decisions. |
| [Encoding and merging an ID](evidence/merge-input-20261213/README.md) | **Measured loss.** PK-19d at `4fa36dc`. Shuffled IDs reached 1.16–1.30× Prost speed by CPU for encoding and 1.18–1.22× for reading. Keeping the bytes and immediately merging them fell to 0.87–0.91×. Merging from a prebuilt copy after encoding reached 1.02–1.09×. If the caller already holds a valid message, [borrowing the update](guides/performance.md) saved 39–41% pbrs CPU. | [PK-19f at `0c2fb0d`](evidence/merge-input-20261213/copy/README.md). Reading a fresh copy after the same write used 48–61% more pbrs CPU than reading a separate slice. Run `bash docs/evidence/merge-input-20261213/copy/replay.sh`. Keep both output contracts and [narrower writer regressions](evidence/reused-id-20261213/README.md) as controls. |
| [One ID versus many occurrences](evidence/varint-merge-20261213/continuations/README.md) | **Two trials held.** PK-19g at `ab8e903`. Combining continuation bits saved 8–15% of simulated instructions on 80 mixed-width values. Both trials helped individual shuffled IDs but used 9–12% more CPU for the mixed message, losing 63 of 64 pairs. [The retained test](../tests/runtime.rs) at `25dd597` covers 1,020 combinations. | Run `bash docs/evidence/varint-merge-20261213/continuations/replay.sh`. PK-19h below holds values, order and destination lifetime fixed. |
| [Splitting a merge into calls](evidence/varint-merge-20261213/splits/README.md) | **Measured below target.** PK-19h at `4a1bb82`. On 80 occurrences of one ID, pbrs achieved 1.11–1.43× by CPU against the faster Prost control. Three of 24 same-build p99 comparisons lost. All four readers rejected 860 truncations. Google upb left [different values after failure](guides/performance.md#keep-the-original-on-a-failed-merge) in 815 cases. | PK-19 / BM-03. Run `bash docs/evidence/varint-merge-20261213/splits/replay.sh`. Each extra call added 42 simulated instructions including the loop. See the private helper trial below. |
| [Unknowns in generated merges](evidence/varint-merge-20261213/unknown/README.md) | **Trial rejected.** At `d41a388`, outlining capture and insertion added one instruction per known field in the split workload. Eleven controls exceeded the 1% limit on both links. [The regression at `5ba7ae0`](../tests/runtime.rs) checks size and order after interrupted merges. Both Google Python backends agreed. | PK-19 / BM-03. Run `python3 -B docs/evidence/varint-merge-20261213/unknown/replay.py`. Try whole-key matching for common one-byte scalar tags. Preserve [non-minimal keys](evidence/bounded-tags-20261212/README.md), wrong wire types and unknowns. Measure generated size, large schemas and complete reads. |
| [Merging reflected messages](guides/performance.md#what-happens-with-runtime-descriptors) | **Tested.** PK-19e at `56592dc`. A typed zero previously replaced 150 even though its encoding omitted that field. [Four regressions](../tests/dynamic.rs) check implicit and explicit defaults, oneofs, signed zero, unknowns, nested updates and collection values against wire behavior. The checked results agree with Google Python upb 7.35.1. | Run `cargo test --locked -p pbrs --test dynamic dynamic_merge_`. PK-18 / BM-03. Compare new and existing children, list appends and map replacements with `prost-reflect`. Match validation and ownership. CPU, allocations and latency for this correction are unmeasured. |
| [Merging generated messages](guides/migration.md#how-do-i-merge-two-messages) | **Partial.** [PK-19a at `2baf2fa`](evidence/scalar-merge-20261213/README.md) removed one allocation for three populated implicit-scalar inputs. Their dev-loop CPU ratios reached 6.77–11.17× against Prost encoding into a reused buffer and merging. All-default `Scalars` reached 1.88–1.89×. None of the four pre-encoded cases reached 3× on both CPUs. Five byte-buffer controls slowed in the mixed executable. | PK-19 / BM-03. Start with `bash docs/evidence/scalar-merge-20261213/replay.sh`. Check warm and cold all-default sources against nonempty updates. Follow the PK-19b byte-input results above. Keep typed, reused and pre-encoded inputs separate. Verify varying destinations, unknowns, optional values and duplicate children before extending the direct path. |
| [Field names and first reads](evidence/field-names-20261213/README.md) | **Placement depends on spelling.** SB-08a dev-loop at `bcfe675` found a 48-byte extra allocation after a rename. [GN-04a at `d22c80e`](evidence/field-names-20261213/first-child/README.md) saved one allocation on populated scenario inputs in a trial. Reject it. Empty reads rose from 51 to 80 instructions, and a sibling-only read took 5–8% more CPU. | Separate moving one child from removing the entire cold group. Include empty parents, a later child, mixed reads, memory and tails across the split. The packed-name rule remains open. |
| Generated codec and ownership | **[7 of 140 comparisons](evidence/readme-20261214/README.md#protobuf-with-owned-output) reached 3× Prost** in all three dev-loop runs at `754d694`. First encode accounted for three. Repeated encode, owned decode, full read and construction each had one. Prost won 23 of 28 construction cases. The survey includes a handwritten Person control. Four-level full reads reached 0.281–0.322× Prost. [On `c0daf5a`](evidence/codec-first-read-20261212/README.md), the four-level inclusive CPU ratio reached 0.295–0.315× by default and 0.907–0.951× with owned children. [Two nested builder trials](evidence/codec-nested-20261211/README.md) improved depth four and eight but regressed depth one in all eight pairs. Both were held. Prost won all 14 already-owned HashMap inputs. A private leading-empty optimization sped a large parse but slowed an ordinary 8-byte body 1.8–6.3%. | BM-03/PK-19/PK-27. Retain unknown fields, duplicate-child merge, input ownership, partially merged errors and untouched shared forwarding as controls. Comparable merge, size, generated clone, JSON/text and a full 1–64 MiB matrix still lack qualification. [Codec data](evidence/codec-candidate-20261207/README.md) · [Held parser trial](evidence/native-self-parse-20261207/empty-child-backing/borrowed-prefix/README.md) |
| [Selected `bytes` controls](../tests/proof/codegen_parity/bytes.md) | **Partial.** At [`3d4dcd9`](evidence/shared-byte-values-20261214/README.md#verify-behavior), 39 value cases and 21 selector checks passed. Removing a parsed duplicate key can expose the prior pbrs value while Prost removes the key. With reflection disabled, complex schemas outside the typed subset lack JSON and text methods. | GN-02. Run `python3 -B tests/proof/codegen_parity/run.py --only bytes --output "$(mktemp -d)/controls"`. Keep the duplicate-key and compile-fail cases visible. A passing run requires both known differences to reproduce. Review map removal semantics separately from wire encoding. |
| Build, migration and platforms | **Partial.** Precompiled descriptor input works. At 1,000 messages the lean generator used 2.11× Prost's generation CPU and emitted 12,925,901 vs 412,622 bytes in the aligned historical campaign. Generated accessor methods, fixed service-stub choices and Prost field/derive/custom service-generator code require migration. The alloc-only profile cross-builds for Cortex-M with host-side semantics. | GN-02/GN-03/GN-05, CG-17/18, SB-09/15. Rerun clean and incremental checks, full release build, RSS and size on a downstream crate. New source-to-descriptor generation entirely in Rust, other embedded targets and actual firmware execution have separate open gates. [Generation and build data](benchmarks/codegen-aligned-20261110.md) · [Rust frontend status](rust-frontend.md) · [Embedded consumer](../tests/proof/alloc_runtime/README.md) · [Migration choices](guides/comparison.md#choose-a-migration-path) |

## gRPC client and server

The feature inventory covers every A/G filename at the inspected [upstream proposal revision](https://github.com/grpc/proposal/tree/80f4562cb5f659ab4c7c4ba07e83d9d29b495009). It contains 90 A and two G proposals, including drafts. By unique ID, the revised local classifications are **13 shipped, 27 partial, 44 planned and eight boundaries**. Grouped or repeated table entries count once per ID. The full [gRFC matrix](grfc.md) lists each capability and limitation. Language-specific L proposals and project-process P proposals are outside the cross-language count. SDK adoption, Tonic API shape and original upstream test execution need their own checks. Ordinary base64 metadata has cross-language evidence. Draft G1's negotiated binary form, setting `0xfe03`, is a separate deployment boundary.

| Scope | What works | Remaining functional gap and acceptance |
| --- | --- | --- |
| Empty metadata on both endpoints | [RX-09a at `5e618c5`](evidence/grpc-empty-metadata/README.md) removes the heap request from an empty clone. Response construction used 92 instructions, down from 119. The reserved-key control improved in 24/24 pairs. | Remeasure both endpoints with the same peer and codec, including nonempty headers and retries. Check allocations, CPU and p99 under contention. The local API measurements leave C5 and D4 open. |
| Starting an upload or a bidirectional call | [CL-09a](evidence/cl-09a/README.md) shrank the initial upload buffer. [CL-09b](evidence/cl-09b/README.md) saved 1–2 client allocations on calls with deadlines. [SV-09a](evidence/sv-09a/README.md) saved one server allocation and [SV-09b](evidence/sv-09b/README.md) reduced the bidi poll frame to 4,088 B. [CL-09d](../pbrs-grpc/tests/policy_retry.rs) verifies that the first reply wakes the replacement reader before trailers, with retries on and off. | Recheck constrained stacks, byte budgets and cancellation with long-lived streams. Compare complete calls against Tonic at fixed tail budgets and repeat at matched request rates. |
| Health configuration | [CH-05a](evidence/grpc-health-config/README.md) agrees with grpc-go on 11 direct inputs. Invalid initial DNS policy fails. Invalid refresh retains the last valid method limit. [CH-05b · `150d270`](../pbrs-grpc/tests/lb_health.rs) verifies one Channelz and log error per unsupported Watch while keeping the connection eligible. | Verify live Watch fallback and recovery against an official SDK. Track picker generation separately. |
| Discovery and client policy | A2 DNS choices select the first matching config for Rust language, OS hostname and percentage. Actual RPCs covered modern and legacy initial round robin, method limits on refresh, invalid retention and no-match fallback. The official Go peer also routed valid standard choices across two backends. | **A2/A21/A24 partial.** An all-unknown list preserves the active method limit. At `ad8b3b2`, native and grpc-go accept an invalid unused option after a usable policy at startup and on refresh (CH-03d). At [9ed0d62](https://github.com/mingley/pure-protobuf/commit/9ed0d622660a4e56a625bcce1017e8aa3b1a90ac), a selected `pick_first` string rejects startup and preserves the active request limit on refresh. `null` uses defaults. At [`a743e2b`](evidence/grpc-a2-dns-20261208/README.md#native-load-balancer-refresh), live DNS changes routed calls to both backends (native 16/16, grpc-go 17/15). Three native round trips back to sticky routing preserved a stream and drained retired connections (CH-03b). At [`1c6e37f`](evidence/grpc-a2-dns-20261208/README.md#startup-recovery), opt-in cold recovery and caller defaults passed live unary tests (CH-03c). At [`586b98d`](evidence/grpc-a2-dns-20261208/README.md#limits-on-a-waiting-request), native and Go both sent a waiting 28-byte unary and rejected a fresh one under the new 16-byte limit. With invalid initial DNS, the Go call ended before recovery (CH-03e). Repeat with a streaming request before extending that conclusion. System TXT still lacks TCP fallback and multiple nameservers. Balanced TLS and grouped A61 addresses remain separate. [Resolver contract](resolver-contract.md#dns-service-config-choices) · [Native and grpc-go policy controls](evidence/grpc-a2-dns-20261208/README.md#dns-load-balancing-policy-validation) |
| Keepalive and reconnect | [CH-09c](guides/transport-controls.md#when-the-server-reports-too-many-pings) fixes an A8 gap at `1dec187`. A replacement pinged after 63 ms with a 60 ms setting. Both timer modes now wait at least 120 ms and an accepted direct-channel response can finish on the old socket. | Test native server enforcement and review the idle default against A8. |
| Retrying one of two concurrent RPCs | [CH-09d](guides/transport-controls.md#can-an-open-stream-finish-when-another-call-retries) reproduced a broken pipe on `2bf3306`. After GOAWAY or `REFUSED_STREAM`, direct, IPv4 resolver and URI-balanced clients now retry one unary call and finish the accepted stream. | Test replacement without a retry, address removal and re-addition with a late failure, and health and load reports from a draining connection. |
| RPC lifecycle and retries | Unary and server-streaming policy retries, unary hedges, receive timeouts and shared throttling have peer evidence. At `47d6a9803` all six bounded upload cases match grpcio and archived grpc-java, including the gated live producer, pushback, exhaustion and commitment. | **A6 partial.** At `76e29e5` [bounded bidirectional calls](evidence/grpc-a6-bidi-replay/README.md#retrying-with-an-open-sender) match grpcio and grpc-go on all eight cases, including an idle open sender. All three also delivered a third write after a retryable rejection. Local write outcomes can differ after commitment. At `887f3bb` [client uploads rejected before EOF](evidence/grpc-a6-closed-upload-replay-20261207/README.md#when-the-server-rejects-an-open-upload) recovered 5/5 in each client, up from 0/5 in Rust. Rust and grpcio delivered the prefix during an idle pause. Go delivered it after release of the third write. A [native contention test](service-config.md#two-uploads-and-recovery) separates loss of replay storage from retry throttling. Cross-client outage behavior remains open. Streaming hedges, upload receive timeouts and binding log events to committed attempts remain separate gaps. [Three implementations](evidence/grpc-a6-closed-upload-replay-20261207/README.md) · [Retry contract](service-config.md) |
| Balancing and xDS | ORCA per-call and out-of-band have grpc-go wire evidence. Native priority, ring hash, least-request, outlier detection, WRR and weighted pick-first have scoped selectors and tests. [CH-07a at `9e9e68e`](../pbrs-grpc/src/lb/least_request.rs) checks every ordered pair for two ready endpoints with either busy and after release. The [live least-request test](../pbrs-grpc/tests/lb_ring_hash.rs) still uses random picks. | **Partial / missing.** Flat resolver addresses do not deliver hierarchical priority membership. Some in-flight/outlier/load-report paths cover unary attempts only. The xDS control-plane client, ADS resource handling and policy delivery remain open. Check live LDS/RDS/CDS/EDS configuration with a real control plane before advertising the corresponding xDS behaviors. [xDS contract](xds-contract.md) · [Proposal-by-proposal scope](grfc.md#xds-control-plane) |
| Observability and credentials | Channelz, binary logs, hooks for OTel metrics/tracing, TLS/mTLS, CRLs, ALPN, SPIFFE leaf matching and authorization exist. grpcio exercised 22 binary-log RPCs and 32 rich-status observations. Optional tracing has 37 archived rows. [GF-07m on `c9b5ed2`](service-config.md#who-cancelled-the-server-stream) covers trailers-only `CANCELLED` and cancellation during a blocked server-streaming upload. | For A16, [hedged requests](evidence/grpc-a16-hedge-20261212/README.md) now log once in the two-backend replay. Queued sender failures, A66 compressed-message histograms, A72 client/terminal stream spans and binary trace propagation, A91 OTel instruments, and A118 failed-handshake metrics remain open. A69 CRL reload and A87 trust-domain bundle selection are partial. Async credential acquisition/refresh and six credentialed cloud procedures have distinct implementation and operator gates. [Exact peer records](evidence/grpc-w3c-tracestate-20261207/duplicates/archive-6cccf5a.json) · [Credentials contract](credentials-contract.md) · [Observability matrix](grfc.md#observability) |
| Tonic migration, browser and codec APIs | Applications can keep Tonic with pbrs messages or use existing Prost messages with native gRPC. Native supports four RPC shapes, Tower adapters, and binary/text gRPC-Web on HTTP/2 for unary/server streams. | Timeout/deadline semantics, queueing/backpressure, custom executors, request metadata typing, exact Tower/builder signatures, balanced TLS and native HTTP/1.1 remain scoped differences. HTTP/1.1 uses the Tower/Hyper recipe. The audited lock pins Tonic 0.14.6. The 0.14.9 endpoint adds three reset-stream options: compare the disable/default behavior as well as names. [API matrix](guides/comparison.md#7-feature-parity-with-tonic-tc-08) · [Newer Tonic endpoint](https://github.com/grpc/grpc-rust/blob/tonic-v0.14.9/tonic/src/transport/channel/endpoint.rs) |

Production transport uses the [in-tree backend derived from `h2` 0.4.19](../pbrs-grpc/src/h2_backend/README.md). H2-01 found too little attributable cost to justify a replacement. H2-16 can revisit that decision with multi-core profiles, frame/wakeup costs and a measured bottleneck. [Backend decision and measurements](decisions/h2-engine.md) · [Pinned dependencies](../Cargo.lock)

### Endpoint performance

**Counting streaming RPCs.** At [`6892ee6`](https://github.com/mingley/pure-protobuf/commit/6892ee61ae4128dfc67a209dfc7bb79742f556ce),
a quick upload of 20 messages reported 20 RPCs. SB-27t separates RPCs
from messages and pairs in [`smoke` and `client`](benchmarks/running.md#read-streaming-results)
and excludes warmup from the endpoint tables. SB-27u keeps
[process totals](benchmarks/running.md#check-cpu-attribution) with each
pair. A shared sample cannot qualify a server ceiling or supply CPU
for an individual round. Use the separate
[`load` measurements](benchmarks/running.md#collect-separate-endpoint-measurements)
for endpoint comparisons.

**Verifying versions.** SB-27s fixes stale `rpc-bench` report fields
identified in the [RX-10l smoke](evidence/rx-10l/README.md#how-much-did-the-observer-change).
Native and Tonic clients now record the versions selected by the benchmark
lockfile. Use [the JSON check](benchmarks/running.md#check-which-libraries-ran)
and keep the source SHA with each result. For older runs consult the lock
at the recorded SHA.

[SB-27q · `a1ee165`](evidence/grpc-endpoints-20261216/README.md) completed
1,048,576 timed and 98,304 allocation-counted RPCs without throttling.
On plaintext, switching only the client against Tonic gave 1.20× unary
throughput. Switching the server under the pbrs client gave 1.36× unary
and 0.80× four-reply throughput. Four-reply p99 was worse in all eight
plaintext and TLS blocks under that client.

[SB-27r](evidence/grpc-endpoints-20261216/README.md#where-does-the-four-reply-gap-appear)
found higher first-response p99 in 15/16 plaintext blocks, including all
four with warmups. With observation off, completion p99 was higher in
16/16 blocks. [SV-09d](evidence/sv-09d/README.md) removed a redundant
receive and flush after the last reply but saved just 0.79% of instructions.
[SV-09h](evidence/sv-09h/README.md) at `255b61f` skips the interceptor
if synchronous binary logging consumes the deadline. Both routes send
one status 4 and serve the next request on the connection.
[SV-09g](evidence/sv-09g/README.md) fixed a copied timeout on
a request with ordinary headers. Before `a088da2`, a 20 ms timeout in
cloned metadata was ignored unless an unrelated header changed. Both
service paths now expire at 20 ms and release the single permit.
Untouched metadata reuses the timeout parsed at admission. No new
endpoint timing is attributed to this fix.

[SV-09f](evidence/sv-09f/README.md) installs the original deadline once.
Server instructions fell 2.12–6.61% across six finite-timeout cases
on the measured patch. The same application checks passed on Server and
Router. Keep handler construction, tightened metadata, cancellation,
logging and deadline checks in all timing comparisons. The previous
[SV-09e](evidence/sv-09e/README.md) reduced server instructions 3.52% on
direct unary and 2.20% on four replies with eight slots, both with a
five-second client deadline. Check CPU and matched-rate p99 separately.
There is no new Tonic throughput comparison for this change.

[RX-10f](evidence/rx-10f/README.md) fixed the native client, Prost and eight
in-flight calls. With eight queue slots and the server socket observer
off, first-reply p99 was 958 µs on pbrs and 431 µs on Tonic. With it on,
request read to response headers alone took 671 vs 194 µs at p99. The
observer shifted tails and one-slot results varied. Keep both controls.

[RX-10g](evidence/rx-10g/README.md) counted fewer instructions per RPC on
the pbrs server (39,116 vs 60,756). The same client woke tasks more
often (6.19 vs 4.69 times per RPC). These separate profiles cannot
explain an individual slow call.

[RX-10h at `5dda141`](evidence/rx-10h/README.md) tracked the same streams
through each stage. At eight slots, pending acceptance took 458 vs 141 µs
p99 on pbrs and Tonic. Dispatch to first poll favored pbrs (31 vs 115 µs).
For requests with final DATA already in memory, first poll to header
submission still took 376 vs 51 µs. At one slot the order changed.
With tracing off, Tonic led at first reply p99 in all four eight-slot blocks.

[RX-10i at `8f86430`](evidence/rx-10i/README.md) separated work inside
polls from gaps between them. With final DATA already observed, 952/16,324
pbrs streams needed a second poll at depth eight, compared with 0/16,275
on Tonic. The wait preceded handler entry. In a second native run, the
851 streams that entered `select!` with no Tokio task budget left were
exactly the streams that started the handler later. At depth one there
were no such gaps.

[RX-10j at `ee944ee`](evidence/rx-10j/README.md) accounted for all
190,346 charges at eight slots. Write readiness used the last unit in
317 of 725 exhausted polls. Skipping an empty receive failed to improve
first reply or completion p99 and hurt two-connection latency in 3/4 pairs.

[RX-10k at `83af17c`](evidence/rx-10k/README.md) matched all 30,956
write grants to socket calls. At eight slots the 8 KiB trial cut separate
final DATA and trailer writes from 7,983 to 1,810. Untraced throughput
lost three of four pairs. Keep the current 4 KiB threshold.

[RX-10l at `0196d06`](evidence/rx-10l/README.md) followed 422 delayed
handlers. For 396, the connection finished another poll with budget left
before Tokio dispatched their wake. No complete connection poll intervened
after insertion into the ready queue. The observer increased eight-slot p99.

[RX-10m at `6892ee6`](evidence/rx-10m/README.md) tried yielding once after
admission. The trial cut eight-slot handler delays from 1,003 to 156 in
two traced orders. Completion p99 improved in only 6/12 untraced pairs.
The trial stays out of production.

[RX-10n at `2f75b7a`](evidence/rx-10n/README.md) deferred all 111
observed calls that lost budget between admission and first poll. Of the
766 handler checks still delayed, 765 had no budget at admission.
Completion p99 improved in 5/12 pairs at eight slots and 3/12 at one.
Keep both scheduling trials out of production.

[RX-10o at `525860a`](evidence/rx-10o/README.md) matched 49,152 first
replies to server events. At eight slots, 32 of 126 slow native calls
waited for a deferred handler. The remaining 94 had a median first
decode of 1,094 µs. At one slot, no handler deferred. Tracing lowered
one-slot native throughput by 22% in paired medians.

[RX-10p](evidence/rx-10p/README.md) found that only 6/50 later slow
calls without their own deferral overlapped an older stream's wait,
compared with 1,333/11,661 outside the tail. At eight slots, Tonic won
first-reply p99 in 20/24 untraced pairs. At one slot, the median from
the later of producer entry and header write start to DATA write start
exceeded Tonic's in both traces.

[RX-10q](evidence/rx-10q/README.md) traced the one-slot wait to the
interval between channel receive and HTTP/2 submission in 159/189
selected calls. At eight slots that interval was usually only 1 µs,
yet Tonic won first p99 in all 24 untraced comparisons.

[RX-10r](evidence/rx-10r/README.md) held the first-yield change.
The pilot sent one reply in the first DATA frame in 509/512 one-slot
burst calls, compared with 2/512 before. Writes increased and the
first-p99 result reversed against the identical baseline. Fixed-rate
runs stopped after one and eight rejected offers respectively.

[RX-10s](evidence/rx-10s/README.md) tested a lower rate. The client
rejected 103 of 25,344 offers, all on burst traffic. No complete group
met both lag and admission limits. The separate [writer analysis](evidence/rx-10s/writer/README.md)
found 41 of 100 selected slow calls without handler deferral spent over
half their first-reply latency after the first server write. None spent
half between DATA submission and the first payload write.

[RX-10t](evidence/rx-10t/README.md) traced 25,344 offers. Eight calls
were active throughout four rejected decisions. Two decisions overlapped
possible completions. The six rejections cannot explain all 103 in the
untraced run. On the [closed-loop client](evidence/rx-10t/reader/README.md),
18 of 96 later slow calls without handler deferral spent over half their
latency after reading the complete first reply frame. A median of 34
other calls began and reached their first decode during those waits.
For 113 of 121 deferred calls, most time elapsed between service poll and
headers.

[RX-10u](evidence/rx-10u/README.md) places at least half of first-reply
latency after HTTP/2 stream queue delivery for all 18 flagged calls.
Another RPC independently bounds 16. Wake, polling and decoding still
need separate timestamps. In a [different group](evidence/rx-10u/deferred/README.md),
109/121 deferred calls spent over half their delay in same-thread
connection polls before wake dispatch. None spent half between dispatch
and the next handler poll.

[RX-10v](evidence/rx-10v/README.md) shortened Tokio's event interval
on each server with the same native Prost client. All 135,168 closed-loop
calls completed, but eight-slot burst first-reply p99 changed direction
on the repeat. No fixed-rate workload passed admission, lag and rate
checks twice. In the [worker follow-up](evidence/rx-10v/wake/README.md),
12 slow waits with low CPU occupancy collapsed into two overlapping
groups on two workers during one launch. [Matching writes to calls](evidence/rx-10v/worker/README.md)
showed that 725/767 and 1,879/2,107 writes in the two captures served
only RPCs begun after the wait started. Check trailer readiness and
compare client wake and decode
per stream. The untraced p99 varied too much to select a scheduler change.

[CL-09h · `071d571`](evidence/cl-09h/README.md) removed both metadata
boxes and most map clones seen in [CL-09g](evidence/cl-09g/README.md).
The client saved seven allocations and 648 requested bytes per call on
plaintext and TLS with one request in flight. At 128, the saving shrank
to 2.2 allocations. Tonic won 3/4 plaintext throughput pairs at that load.
The Go server used 97–98% of one core with pbrs.

[CL-09i · `af77c38`](evidence/cl-09i/README.md) traced the 5,176-byte
allocation to `Channel::unary`. The [held patch](evidence/cl-09i/smaller.patch)
saved 1,296 bytes per call and passed the 256 KiB stack check. It lost
7/8 throughput pairs at one in flight over TLS. Both runs had worse
paired p99 on that workload. With [both drivers in both binaries](evidence/cl-09i/README.md#does-the-tls-loss-also-affect-tonic),
the paired throughput ratio was 0.888× for pbrs and 1.002× for Tonic.
The benchmark never sets a deadline. Main retains the original call layout.
On three server cores for grpc-go and one per generated client, this
revision led Tonic 0.14.9 in 16/16 throughput pairs. None reached 2×.

[CL-09j · `b4c4ea1`](evidence/cl-09i/split/README.md) tested each change
separately. Removing the forwarder saved 360 bytes at construction.
Pinning the response saved 936. Both won 2/4 throughput pairs with
higher paired median client CPU and p99. Both remain on hold.

[CL-09k](evidence/cl-09k/README.md) saved only 0.715% of instructions
on live interactive uploads. Both allocation counts and requested bytes
were unchanged on the open streams. Keep the existing cancellation path.

[CL-09l](evidence/cl-09l/README.md) reduced requested bytes by 2,400
on unary and 208 on server streaming with a five-second cap. Counts
stayed flat across 96 pairs. All 127 deadline, cancellation and timeout
tests passed in the candidate.

[CL-09m](evidence/cl-09m/README.md) completed 147,456 measured calls.
For capped unary the paired trial / baseline CPU ratios were 0.995×
paced and 1.005× closed. All 72 paced windows exceeded the lag budget.
Massif found no increase in process stack use. Native per-call peaks,
memory after drain and qualifying p99 measurements remain open.

[CL-09n](evidence/cl-09n/README.md) isolated offer scheduling. The
earliest of 90,000 admissions was 17.464 µs late against a maximum
previous budget of 16.624 µs. Even the generator alone needs a
qualified host before another deadline comparison.

[CL-09o](evidence/cl-09o/README.md) separated wake, handoff and admission.
Even with an early wake, the datagram handoff alone exceeded 16.6236 µs
on 28,264 of 30,000 offers. The CPUs were pinned but shared.
[CL-09p](evidence/cl-09p/README.md) accounted for all 90,000 attempts.
The queue rejected 45 in one 26.524 ms gap. Even submission p99 alone
missed the widest budget in every window. In the [phase test](evidence/cl-09p/phase/README.md),
2,793 of 3,719 late submissions followed an on-time previous submission
and timer read. The busiest clock phase was stable in both halves of
all 12 windows. [Across both runs](evidence/cl-09p/lag/README.md),
62,887 and 66,184 admissions missed the budget in the handoff alone
despite on-time submission and no earlier pending receipt.
Repeat with physical isolation and interleaved offsets.

**Next check.** Repeat the TLS comparison with a second peer and measure peak stack
and memory after drain. Keep cancellation, reconnect and mixed headers.
Compare p99 at fixed offered load and throughput under shared p99 and
error limits. Keep [three-core peer results](benchmarks/README.md#unary-client-update)
separate from the earlier one-core server runs.

[CL-09e · `e497ac1`](evidence/cl-09e/README.md) lets repeated eligible POSTs
reuse their standard headers. Against a fixed Tonic server, instructions
fell 2.1–5.8% on five profiles. Longer heap checks reported fewer
allocations in 12/12 pairs. Timing varied and the TLS follow-up reached
0.91× throughput and 0.75× inverse p99 relative to the prior client.
[CL-09f](evidence/cl-09f/README.md) added Tonic, rotated all four client
positions and measured 32,768 calls after 256 warmups per process.
The new client reached 1.25× Tonic throughput over TLS. Relative to
the previous pbrs client, median ratios were 1.04× over TLS and 0.94× on
plaintext, within the variation between identical builds. The earlier
TLS loss remains unresolved. The [independent HTTP/2 test](../pbrs-grpc/tests/endpoint_origin.rs)
now exercises reuse across fresh TLS connections after a change of
scheme and authority. Repeat timing with 16 connections and competing
routes. Keep serial requests and the 128-byte cache limit as controls.

[CL-09c · `a1ee165`](evidence/cl-09c/README.md) saved two client allocations
and 864 requested bytes for 16 queued uploads or bidirectional messages.
Compare incomplete uploads against Tonic separately. [SV-09c](evidence/sv-09c/README.md)
saved one server allocation but raised instructions on every shape and
failed at TCP accept on a 100 KiB worker. Keep the current server and
repeat that control at accept before tuning the request future.

[SB-27n at `240cf1a`](evidence/grpc-endpoints-20261214/README.md) completed
1,048,576 timed RPCs across the four Prost pairings, with and without TLS.
With the Tonic server fixed, native client unary throughput reached 1.25×
on plaintext and 1.18× on TLS. With the native client fixed, the server
reached 1.51× and 1.28× respectively. Four-reply TLS server p99 was
1.37–2.08× Tonic's in every block. With [warmup and full payload checks](evidence/grpc-endpoints-20261214/README.md#does-the-tls-delay-appear-before-the-first-reply),
first-reply and completion p99 favored the same server in all eight pairs.
Each server won four. Interleave placements with equal CPU budgets and
vary warmup and body checks independently before tuning the server. All 32
[constant-rate runs without reply delays](evidence/grpc-endpoints-20261214/README.md#scheduled-load)
exceeded the scheduling lag limit. Resolve RX-10 before using those rates
for capacity or tail claims. Earlier results follow at their original pins.

| Experiment | Admission, timing and cost | Missing comparison |
| --- | --- | --- |
| Fixed **Tonic server**, swap clients, same Prost codec | The [original comparison](evidence/grpc-matched-endpoints-20261203/README.md) reached 1.19× unary and 1.41× four-reply throughput for native. In the [7235370 dev-loop sweep](evidence/grpc-client-four-reply-20261211/README.md) native served 99.19/99.68% of 16,000 offers/s with 2.30/2.31 ms completion p99. Tonic served 97.58/93.02% with 2.74/3.90 ms p99. | Both missed admission at 32,000/s. At 2,000/s Tonic had lower p99 in block one and both missed the latency budget in block two. In [a separate traced run](evidence/grpc-offer-trace-20261211/README.md), 3,169 of 6,595 rejected offers at 32,000/s had all 32 starts pending at the pre-check timestamp. In [SB-27d](evidence/grpc-constant-pacing-20261211/README.md), a separate timer reduced overload rejections but increased low-rate p99 and CPU for both clients. Neither generator passed the headroom check. SB-22 needs independent hosts, sustained load, TLS and concurrency sweeps. |
| Fixed **native client**, swap servers, same codec | Native reached 1.50× unary and 0.80× four-reply throughput in the original screen. Paired four-reply p99 was 1.88× Tonic's. In a later separate-core screen, native served 99.56/99.73% at 16,000 offered RPC/s with 2.41/2.18 ms completion p99. Tonic served 98.29/97.49% with 2.60/3.03 ms p99. | Both missed the 99% admission floor at 32,000/s. At 8,000/s Tonic met the budget twice and native once. The reporter now rejects missing or duplicated measurement blocks before printing a verdict (`51fe991`). These were short, one-host runs on frozen historical binaries. Their successful/s clock omitted drain, so rerun before comparing rates with `7235370`. CPU uses active process windows and allocations came from separate runs. No sustained capacity or current-candidate speed follows from this screen. [All rates, rejections, heap and CPU](evidence/grpc-four-reply-offered-load-20261207/README.md) |
| Wake requests, fixed **native server** | In the [local four-reply check](evidence/rx-10b/README.md), the native client saw one wake through response headers and Tonic saw two. The body needed zero with eight slots, two with one slot and four with paced replies on both clients. | This counts callbacks at three futures with one active call. Connection drivers, the application producer, cross-thread work and Tonic server wakes remain outside the measurement. |
| Server waits on one and four calls | [Per-call traces](evidence/rx-10c/README.md) found two successful refills per one-slot burst and one empty refill per paced call. Only the small-window control waited for HTTP/2 send capacity. | A pending poll can occur without a matching callback. [Loaded server comparison](evidence/rx-10d/README.md) covers one arrival rate. Time per wait and worker migration remain open. |
| Streaming, TLS, compression and deployment | Native/Tonic wiring exercises unary, upload, download and lockstep bidi with identity/gzip. The historical TLS matrix had 144 passing wiring cells. The load tool also implements pipelined bidi for selected peers. | SB-21/SB-24/SB-22. Qualify full streams at the same error/rejection budget, actual negotiated TLS/ALPN/cipher and window sizes. The historical native/native cipher differed and Tonic/Tonic lacked same-session observation. Capture deadline, cancellation, overload, first-reply and completion tails. Repeat over real NIC/RTT and independent hosts. [TLS evidence](evidence/sb24-matrix.md) · [Original QPS workers](evidence/qps-sb10.md) · [Full per-endpoint contract](benchmark-contract.md#product-performance-targets) |

Freeze schema, compression, ownership mode, build flags, transport settings, endpoint CPU budget and producer depth. Preserve all offered, admitted, rejected, failed and completed calls. Publish both endpoint CPU and allocation counts/bytes separately from timing. Record losses and the confidence interval for **each** cell. Time ratio is peer time divided by pbrs time. Throughput ratio is successful pbrs rate divided by successful peer rate. Use at least five randomized paired runs per cell on the controlled hardware in the contract before a broad claim. The earlier mismatched gRPC settings and the historical concurrency matrix that actually used four workers are ineligible. [Comparison controls](guides/comparison.md#6-benchmark-fairness-sb-01) · [Invalid and historical claims](scoreboard.md#benchmark-claims)

## Production and release gates

| Gate | Audited evidence | Required next proof |
| --- | --- | --- |
| Native HPACK name reuse during eviction | [RFC 7541 `4.4](https://www.rfc-editor.org/rfc/rfc7541.html#section-4.4) permits reusing the name of an entry being evicted. H2-02a found a checked addition that panicked at counter rollover on `075e9e5`. The [encoder test at `0df1d1e`](https://github.com/mingley/pure-protobuf/blob/0df1d1ed2804d1a5c5d5cf98c908d603a6fafbe4/pbrs-grpc/src/h2_backend/hpack/encoder.rs#L1009) compares five encoded blocks byte for byte with an ordinary counter. | Run `cargo test --locked -p pbrs-grpc --lib test_evicted_overflow`. Only this unit test seeds the counter. Live peers cover ordinary headers. Full HPACK corpus and original HTTP/2 qualification remain separate. |
| Original gRPC interop and HTTP/2 | The pinned registry has 69 cases across 12 suites: 23 passed, 2 failed, 12 unrun, 24 unsupported in their recorded profiles, 6 externally blocked and 2 inapplicable. The original **server** probes recorded framing 5/6 and TLS 0/3. A later run without the upstream checkout recorded two unrun original server cases. Eight local client and two local server adapter checks passed. | IO-08/IO-11/QL-04. Run the unmodified original procedures with known source and tooling. Record each direction, comparator and assertion. Keep harness limitations, actual wire behavior, and passes distinct. The approximately nine-minute C++ reconnect test and the official soak procedures remain open. ORCA functionality has independent peer evidence even where its original procedure is marked unsupported. [Case inventory](../tests/interop/cases.json) · [Runner and pin guide](../tests/interop/README.md) · [Framing/TLS diagnosis](evidence/io09-upstream-triage.md) |
| Resource bounds and runtime safety | Finite-bound smoke and older 24-hour runs exist. One historical run failed a peer cancellation/status assertion after 4h55m. The replacement evidence stops before a terminal result. Scoped Miri, fuzz and sanitizer runs also exist on other revisions. | QG-06/QL-01. Pin current shipping backend, resource limits and host. Exercise slow readers, churn, cancellation, drain and recovery. Record task/FD/permit high-water, RSS and terminal assertions. QG-08/QL-02 cover independent rollout, rollback and longer ownership. Sustained parser fuzz, Miri and sanitizers require results for the claimed revision. [Soak history](evidence/current-h2-soak.md) · [Safety and release gates](release-readiness.md) |
| Workspace dependencies | At [119ce2b](https://github.com/mingley/pure-protobuf/commit/119ce2bfd42cf0ffaf633725a1fe317803c184fc), seven root lockfile patches cleared 13 Cargo Deny advisories. All 173 locked packages retained their dependency lists. [Versions and audit database](security.md#workspace-dependency-audit-december-11-2026) | Use the current RustSec database when checking a deployment lockfile. Consumer applications and standalone benchmark workspaces have their own dependency resolutions. |
| Platforms, packaging and CI | Core/default native gRPC declare Rust 1.85, optional zstd 1.87 and Tonic integration 1.88. Cortex-M alloc-only and s390x compilation, i686 caller-owned TLS and selected desktop builds have different coverage. Published source `065dea4` passed three offline archive consumers, six archived DNS tests, the packaged string getter, live cross-version RPCs, both library MSRV checks and 449 Git-to-archive source checks. | Keep cross-compilation, actual execution, provider availability, versions and full platform support separate. The [December 10 release](release-readiness.md#published-versions) shipped from that SHA. Later changes need fresh qualification. [Quick](RELEASE.md#ci-budget-and-release-qualification) uses one cancellable Linux job. Changes confined to Markdown, archived evidence and the two linted task lists skip the library and wire tests. Full CI, expensive benchmarking, fuzz and long soaks run for their named purpose. [Packaging evidence](evidence/release-candidate-065dea4.json) · [Release budget and owner workflow](RELEASE.md) · [Platform and adapter coverage](status.md) |

The [scoreboard](scoreboard.md#current-standing) indexes all 52 categories: A1–A15 codec/representation, B1–B9 build and tooling, C1–C8 client, D1–D8 server, E1–E5 deployment and F1–F7 correctness gates. As audited, 44 of the 45 A–E categories are labelled `unmeasured` at full qualification and A12 dynamic decode is `partial`. Many have valuable local results. The release rehearsal, a working official worker or a green Quick job establishes its stated scope. Whole-product parity, production promotion and a universal speed ranking all remain open. [Category definitions, comparators and corpora](../bench/scoreboard/categories.json) · [Product promotion criteria](ROADMAP.md#product-scope-and-promotion)

### Local compatibility checks on December 16–17

[Native conformance at `d8f0a51`](evidence/kernel-neighbor-copies/native.json)
passed 5,631 binary/JSON and 909 text cases in each of three runs through
Edition 2023. The [Google-generated runner](evidence/kernel-neighbor-copies/rust-out.json)
still skips 2,796 binary/JSON and 909 text cases and fails the recommended
UTF-8 string extension check. Both outcomes matched the earlier baseline.
The [pinned generator omits extension metadata](evidence/kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
For UK-08, use the same field number on two distinct extendees with
verified string and bytes registrations. Unknown or wrong-wire inputs
must remain opaque. Keep the original Google runner as a control.
The [ownership checks](evidence/kernel-neighbor-copies/README.md#compatibility)
passed strict-provenance Miri for 22 focused tests, a generated
clone test and a fusion probe. The shared Rust entry point passed 19
upstream suites and one local suite
(248 integration tests), plus eleven unit tests including independent edits
after clone, empty slots and replacement after arena fusion. It has [seven documented exclusions](../scripts/test-rust-out-shared.sh).

[Live gRPC checks](evidence/sv-09h/interop.json) used test binaries at
[`d8f0a51`](evidence/sv-09h/README.md), matching the [previous checks](evidence/sv-09g/interop.json),
[SV-09f](evidence/sv-09f/interop.json),
[`24df802`](evidence/sv-09e/README.md#compatibility-checks),
[`850f38e`](evidence/typed-serialize-20261216/empty/interop.json),
[`f80b93b`](evidence/typed-serialize-20261216/interop.json)
and [earlier results](evidence/kernel-byte-runs/interop.json). These counts include repeated cases
across directions. No run failed or needed a retry. Unsupported cases
cover compression and Tonic client cancellation after the first reply.
The broader 69-case registry above remains a separate requirement.
Earlier runs cover
[`9c7aac7` conformance](evidence/cl-09e/conformance.json)
and [interop](evidence/cl-09e/interop.json),
[`d253c78` conformance](evidence/packed-setter-20261216/conformance.json)
and [interop](evidence/packed-setter-20261216/interop.json), plus
[`8282bf9` conformance](evidence/kernel-packed-decode/by-value/conformance.json)
and [interop](evidence/grpc-endpoints-20261216/interop.json).

| Peer profile | Passed | Unsupported |
| --- | ---: | ---: |
| Native and grpc-go, plaintext | 46 | 8 |
| Native and grpc-go, TLS | 46 | 8 |
| Native self-test, mutual TLS | 18 | 0 |
| Tonic mixed peers | 54 | 18 |

For a fresh run with the pinned [Go peer](../tests/interop/go/go.mod),
use the following entry points. The gRPC scripts build release binaries
by default. The [health tests](../pbrs-grpc/tests/lb_health.rs) exercise
the A17 fallback separately.

```sh
bash scripts/conformance.sh
PROTOC="$PWD/target/conformance-build/protoc" bash scripts/test-rust-out-shared.sh
cargo test --locked -p pbrs-grpc --test lb_health
bash scripts/grpc-interop.sh
bash scripts/grpc-interop.sh --use-tls --skip-build
bash scripts/grpc-interop.sh --self-only --use-mtls --skip-build
bash scripts/grpc-interop-tonic.sh
```

## Reproduce and maintain this audit

Run these commands at the repository root to check the plan and replay the saved measurements. The [December 7 Prost survey](benchmarks/running.md#replay-the-prost-survey) needs `--prost-target 3` for this audit. Without the flag it reports the historical 2× results. The scripts read archived samples and do not time your checkout.

```sh
python3 scripts/plan-lint.py
python3 scripts/plan-status.py --ready
python3 -B docs/evidence/readme-20261214/summary.py
python3 -B docs/evidence/grpc-a6-bidi-replay/replay.py
python3 -B docs/evidence/grpc-a6-bidi-replay/between.py
python3 -B docs/evidence/grpc-a6-bidi-replay/between.py --results docs/evidence/grpc-a6-bidi-replay/between-open.jsonl
python3 -B docs/evidence/grpc-a6-bidi-replay/upload.py
python3 -B docs/evidence/grpc-a6-bidi-replay/upload.py --results docs/evidence/grpc-a6-bidi-replay/upload-open.jsonl
python3 -B docs/evidence/grpc-a6-bidi-replay/upload.py --results docs/evidence/grpc-a6-bidi-replay/upload-idle.jsonl
python3 -B docs/evidence/codec-candidate-20261207/replay.py --prost-target 3
python3 -B docs/evidence/codec-first-read-20261212/probe.py
python3 -B docs/evidence/repeated-extend-20261212/probe.py
python3 -B docs/evidence/repeated-extend-20261212/repeat.py
python3 -B docs/evidence/adoption-child-cost-20261212/probe.py
python3 -B docs/evidence/adoption-child-cost-20261212/probe.py --replay docs/evidence/adoption-child-cost-20261212/repeat.csv
python3 -B docs/evidence/reflection-person-20261207/pool-reuse/analyze.py docs/evidence/reflection-person-20261207/pool-reuse/raw
python3 -B docs/evidence/reflection-packed-growth/results.py
python3 -B docs/evidence/reflection-empty-read/results.py
python3 -B docs/evidence/reflection-short-read/results.py
python3 -B docs/evidence/reflection-shared-cache/results.py
python3 -B docs/evidence/reflection-large-pool/results.py
python3 -B docs/evidence/reflection-field-maps/results.py
python3 -B docs/evidence/reflection-name-misses/results.py
python3 -B docs/evidence/reflection-json-names/results.py
python3 -B docs/evidence/reflection-json-entry/results.py
python3 -B docs/evidence/grpc-outage-retry/outage.py
python3 -B docs/evidence/grpc-outage-load/report.py
python3 -B docs/evidence/grpc-outage-load/report.py docs/evidence/grpc-outage-load/repeat.json.gz
python3 -B docs/evidence/grpc-four-reply-offered-load-20261207/report.py
python3 -B docs/evidence/grpc-client-four-reply-20261211/report.py
python3 -B docs/evidence/rx-10b/report.py
python3 -B docs/evidence/rx-10c/report.py
python3 -B docs/evidence/grpc-offer-trace-20261211/report.py
python3 -B docs/evidence/grpc-constant-pacing-20261211/summarize.py
python3 -B docs/evidence/kernel-upb-lifecycle-20261207/dense-prefix/summary.py
python3 -B docs/evidence/kernel-clone-20261207/summary.py | cmp - docs/evidence/kernel-clone-20261207/results.md
```

For competing uploads on one connection, run `cargo test --locked -p pbrs-grpc --lib live_upload_contention_during_pushback`. The [test](../pbrs-grpc/src/client/streaming/upload_retry/tests/contention.rs) checks each early reply through the HTTP/2 reset. Its byte count excludes headers, frame overhead and responses.

For bounded upload retries, run `cargo test --locked -p pbrs-grpc --test policy_retry upload_`. The [peer probe](evidence/grpc-a6-closed-upload-replay-20261207/README.md) checks the five preclosed cases and the live producer gated on the first message.

Run `cargo test --locked -p pbrs-grpc --test resolver a2_dns_` for real native calls and refresh behavior. The [gRPC-Go fixture and pending native LB switch](evidence/grpc-a2-dns-20261208/README.md) provide the independent comparison and the next failing test. `cargo test --locked --manifest-path rust_out_person/Cargo.toml --test roundtrip` covers generated fields, the UK-09a cursor and UK-09b map membership. [Compare both collection APIs with Google](upb.md#comparing-collection-apis-with-google).

For gRFC drift, run `python3 scripts/grfc-drift.py --ref 80f4562cb5f659ab4c7c4ba07e83d9d29b495009` with GitHub access, then repeat at the newly resolved upstream SHA. Check open amendments too: for example [A50 error accounting](https://github.com/grpc/proposal/pull/558), [A61 updates](https://github.com/grpc/proposal/pull/539) and the [HTTPS proxy proposal](https://github.com/grpc/proposal/pull/530). A filename-inventory pass cannot detect missing behavior inside an existing row.

When evidence changes, update the matching task in the [two plans](plan/README.md), the appropriate [gRFC row](grfc.md), [API comparison](parity.md), [interop case](../tests/interop/README.md) or [performance category](scoreboard.md), and this page's affected conclusion. Include the revision, public entry point, peer version, exact command, result, scope and next gate. Keep historical measurements attached to the source that produced them. The [September audit](audit-2026-09-29.md) remains the historical baseline.
