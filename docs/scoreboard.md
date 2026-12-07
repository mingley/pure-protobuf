# Performance qualification

No category has completed the controlled comparisons required by the
[benchmark contract](benchmark-contract.md). Local measurements show useful
improvements and remaining losses; they do not establish an overall ranking.
The [direct parity audit](parity.md) includes reproducible counterexamples and
an earlier deep-read loss. For later measurements and their source revisions,
see the [benchmark results](benchmarks.md).

Start with [benchmark results](benchmarks.md) for readable tables and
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

| Product target | Evidence available today | What remains to qualify |
| --- | --- | --- |
| Pure-Rust wire kernel ≥1.5× upb C and C++ | For eight occurrences of field 64 in a 68-field message, the Rust kernel improved from 502 to 283 ns. Direct C/upb used 126 ns and C++ 139 ns. A sparse control slowed up to 3.8% on one link. [Wide and sparse cases against Google](evidence/kernel-upb-lifecycle-20261207/dense-prefix/README.md) Borrowing field descriptors previously improved six-scalar parse and drop by 1.063× and 1.069× on one host. The empty-wire case favored the previous Rust version. In the repeat, Google C upb used 54% of Rust’s CPU for parse and drop. Generated C++ used 40% for parse, six typed reads and drop. The Rust parse requested four allocations totaling 310 bytes. None of five clone cases reached 1.5× either Google kernel in both captures. | On the same 23-byte six-field input, strict parsing took 1.023× and 1.011× the CPU of partial parsing with all six getters. Both requested four allocations. Caching the six-byte presence buffer saved one warm allocation and slowed empty and mixed-schema requests in both captures. [Allocation ownership and measured tradeoffs](evidence/kernel-upb-lifecycle-20261207/presence-reuse/README.md) Independent-host validation remains open. [Required-field checks and allocation controls](evidence/kernel-upb-lifecycle-20261207/required-validation/README.md) At group size 16, strict scalar parsing used four allocations (310 bytes) in total and Google C upb still used about 65% of Rust CPU. [Fresh and reused messages, retention and direct C control](evidence/kernel-upb-lifecycle-20261207/message-reuse/README.md) A single-unknown-field storage trial saved one allocation and slowed the wide-oneof control about 9% on the ordinary minimal-feature link. [CPU, allocation and Google C/upb results](evidence/kernel-upb-lifecycle-20261207/unknown-first/README.md) C++ decode allocation costs remain open. The official binary-only Rust testee passed the required run and fails one recommended Edition 2023 extension check on both kernels. The upstream-generated Rust testee linked an empty extension registry. [Required registry work](evidence/kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133) [Conformance and skips](evidence/kernel-google-conformance-20261207/README.md) · [Borrowed descriptors, CPU and allocations](evidence/kernel-upb-lifecycle-20261207/borrowed-fields/README.md) · [Typed reads and sparse controls](evidence/kernel-upb-lifecycle-20261207/resolved-fields/README.md) · [Decode and drop](evidence/kernel-upb-lifecycle-20261207/first-message/README.md) · [Clone CPU and allocations](evidence/kernel-clone-20261207/README.md) |
| Rust bindings ≥2× Prost | In three processes on one host, 13 of 140 fixture-and-operation pairs met 2× in every process. Three of 28 owned decodes and two full reads met it consistently. Owned string-key map construction plus encode reached 1.80× Prost at eight 96-byte keys and 0.89× at 64. [Seven map cases with CPU and allocations](evidence/owned-map-keys-20261207/README.md) Transferring a 512-entry typed vector reduced whole-message CPU from 17.93 to 12.42 µs with short keys. For a borrowed 512-entry short-string HashMap, direct collection took 19.31 µs and three allocations against Prost’s 35.67 µs and 1,026. With already-owned inputs Prost won all 14 cases. [Map ownership, wire and CPU controls](evidence/map-bulk-construction-20261207/hashmap-stages.md) [Owned-input comparisons and allocation costs](evidence/map-bulk-construction-20261207/README.md) The tuned `/v1/items` decode reached 1.03–1.23×. At `03f8352`, reading a reflected Person with its owning pool took 311 ns and three heap requests (824 B). The same read took 502 ns with a standalone descriptor and 304 ns with `prost-reflect`. Pooled parse/edit/encode took 418 ns against 731 ns. Replacing one registered schema 1,024 times now releases all retired tables. | Parsing a duplicate child from a slice and reading both values took 92.7 ns by default, 37.7 ns with that child boxed and 26.7 ns in Prost. Boxing made forwarding a shared unread 32 KiB child 11.3× slower. A trial that fused the two merges regressed. Qualify a cheaper lazy merge that preserves shared backing, then repeat on independent hosts. [Choosing eager storage for a child](evidence/native-self-parse-20261207/second-occurrence/boxed-profile/README.md) · [Rejected merge trial](evidence/native-self-parse-20261207/second-occurrence/fused-merge/README.md) · [Duplicate child and allocation costs](evidence/native-self-parse-20261207/second-occurrence/README.md) · [Reflection CPU, allocations and schema reloads](evidence/reflection-person-20261207/pool-reuse/README.md) · [Candidate codec survey](evidence/codec-candidate-20261207/README.md) · [Owned and default nested reads](evidence/nested-read-20261203/README.md) |
| gRPC client and server ≥2× Tonic throughput and ≤0.5× Tonic latency | With a fixed Tonic server, the native client reached 1.19× unary and 1.41× four-reply throughput. With a fixed native client, the native server reached 1.50× unary and 0.80× four-reply throughput. Three newer shared-core four-reply blocks reached 0.98×, 1.07× and 1.11×. Native requested 23.8 kB per stream and Tonic 30.5 kB. Unboxing the native request read worsened first and completion p99 in all three native pairs. [CPU, allocations, matched throughput and rejected change](evidence/grpc-stream-future-copies-20261207/README.md) In a 200 RPC/s paced stream, native had lower p99 and Tonic had lower p50. At eight in flight, with sixteen replies and an eight-slot producer on each server, native reached 1.11× and 1.83× Tonic throughput in two blocks. With sixteen slots it reached 1.10× and 1.48×. At four replies and sixteen slots the faster server changed between blocks. | At 256 offered RPC/s, the native 4 KiB boundary added one socket write per stream. Complete pairs had opposite p99 changes. At the same 4,096 DATA bytes, copying cut socket writes from 99 to 66 over 32 streams and worsened completion p99 in two of four blocks. [Same-payload A/B with a fixed Prost client](evidence/grpc-data-chain-boundary-20261207/same-payload/README.md) [Paced boundary, CPU, allocations and losses](evidence/grpc-data-chain-boundary-20261207/warmed-load/README.md) Generated Prost server request mapping saved three allocation requests (244 bytes) when the handler only took the message. Release throughput and latency for that change remain unmeasured. [TCP call-site and whole-server counts](evidence/grpc-unary-envelope-allocations-20261207/README.md) Repeat paced tails with the generator on separate cores and measure throughput at the same p99/error budget for both directions. [Matched producer depth, p99, endpoint CPU and allocations](evidence/grpc-response-channel-depth-20261207/README.md) · [Endpoint matrix](evidence/grpc-matched-endpoints-20261203/README.md) · [Fixed-response-size streams](evidence/grpc-stream-shapes-20261203/README.md) · [Paced and burst streams](evidence/grpc-paced-replies-20261207/README.md) · [One-core server comparison and rejected trailer priority](evidence/grpc-writer-availability-20261207/terminal-grant/README.md) |

See the [contract](benchmark-contract.md#product-performance-targets)
for the comparisons and the [parity audit](parity.md) for outstanding
Edition 2024 and official gRPC coverage. These are release diagnostics at
their recorded revisions. All three qualification targets remain open.

## Current standing

| Category | Standing | Evidence / note |
|---|---|---|
| A1 fresh encode | unmeasured | Direct first-encode-after-parse and construction diagnostics now exist; historical tonic fresh cells were derived estimates |
| A2 cached encode | unmeasured | Local tables and process gates exist; no controlled-host paired intervals |
| A3 owned decode | unmeasured | Local diagnostics exist; `rpc_sparse`/`tags_32` gates are smoke checks |
| A4 borrowed decode | unmeasured | buffa-view rows; person/TAT sit in an explicit ~3% non-gated band |
| A5 parse+touch | unmeasured | tonic survey checks all populated fields/payload bytes; semantic coverage and independent qualification remain BM-03/SB-15 work |
| A6 merge | unmeasured | No measurements |
| A7 size | unmeasured | No measurements |
| A8 clone | unmeasured | [One-host kernel comparison](evidence/kernel-clone-20261207/README.md) covers five Google-generated message shapes. Generated pbrs versus Prost and independent-host qualification remain open. |
| A9 JSON encode | unmeasured | Not gated, no table |
| A10 JSON decode | unmeasured | Not gated, not measured |
| A11 text | unmeasured | Not gated, not measured |
| A12 dynamic decode | partial | [Native vs prost-reflect](evidence/reflection-person-20261207/field-lookup-empty/README.md) covers dense, sparse, unknown, required and empty messages. The shipping pool-less four-field parse took 403 ns against 250 ns for its peer. Matched C++/upb, hyperpb and independent-host comparisons remain open. |
| A13 allocations/retained | unmeasured | Counting-allocator snapshots exist; upb C arenas and borrowed input buffers are excluded, so total-memory comparisons remain open |
| A14 1–64 MiB | unmeasured | Historical 1–5 MiB tables plus SB-13 diagnostics through 8 MiB; no full qualified 64 MiB matrix |
| A15 mutate-then-encode | unmeasured | Diagnostic declares no winners |
| B1 generation time | unmeasured | SB-09 has five-repeat seeded and realistic-corpus diagnostics; pbrs wins and loses depending on corpus/peer |
| B2 generator RSS | unmeasured | SB-09 reports process RSS, with sampling/shared-page limits |
| B3 generated bytes | unmeasured | SB-09 shows substantial output-size losses; profile/feature equivalence matters |
| B4 clean check | unmeasured | SB-09 reports broad pbrs losses; GN follow-up records measure reductions |
| B5 incremental check | unmeasured | Included in SB-09, not qualified across controlled hosts |
| B6 release build | unmeasured | SB-09 reports broad pbrs losses; later changes need a full matched rerun |
| B7 build RSS | unmeasured | Included in SB-09; same qualification gap |
| B8 binary size | unmeasured | Included in SB-09; historical six-message pair is not the whole matrix |
| B9 no protoc/no C | unmeasured | Rust frontend selected (CG-16/GN-05); integration and packaged-consumer proof remain CG-17/18 |
| C1 unary latency | unmeasured | SB-01 fair rerun favors pbrs p50, tonic empty-unary p99; old mismatched-settings tables are invalid |
| C2 QPS/core | unmeasured | Fair loopback QPS exists; controlled CPU budgets/scaling campaign remains open |
| C3 streaming msgs/s | unmeasured | Fair rerun favors pbrs server-stream/upload, tonic ping-pong; still local diagnostic |
| C4 large messages | unmeasured | SB-01/SB-13 diagnostics exist; no qualified network campaign |
| C5 instructions/RPC | unmeasured | A 72-capture allocation-instrumented server diagnostic improves selected source costs; native shipping CPU and client coverage remain open |
| C6 memory | unmeasured | A recorded 2,400-capture matrix retains large gzip and identity byte losses; retained-memory qualification remains open |
| C7 time to first RPC | unmeasured | SB-12 same-process diagnostic favors tonic; no qualified external-peer campaign |
| C8 CPU/RPC matched load | unmeasured | SB-11 open-loop harness exists; smoke is not a controlled campaign |
| D1 latency at load | unmeasured | grpc-go tables are separate-process but one host, best-of, no intervals |
| D2 QPS (queries per second)/core in SLO | unmeasured | No measurements |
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

1. Finish claim-runner accounting, scenario loading, repeat ordering, and
   peer-setting validation (SB-21/SB-24). SB-21's scenario files alone do not
   satisfy these; optional competitor harnesses are tracked in SB-25.
2. Verify under SB-23 that the repaired perf workflow produces usable base/head
   measurements, then collect at least 30 qualifying runs before SB-20 chooses
   blocking thresholds. Placeholder/error artifacts do not count as measurements.
3. Close QG-05 recovery and QG-06 current-backend resource/soak gates, then run
   SB-15 and SB-22 on controlled Linux x86_64 and arm64 hosts. Preserve
   every loss, unsupported cell, offered-call count, and raw artifact.
4. Publish SB-16's generated scoreboard with reproducible intervals and
   revision-specific correctness links.

See the [2026-09-29 audit](audit-2026-09-29.md) for the repository-wide
findings behind this order.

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
