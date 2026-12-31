# Tonic/prost parity and performance proof

## What is verified?

| Question | Evidence and remaining gaps |
|---|---|
| Does the protobuf runtime conform to the specification? | Google's v35.1 runner exercised 5,631 binary/JSON and 909 text cases through Edition 2023, with zero unexpected results in the [recorded suite](status.md#protobuf-compatibility). The [conformance job on `9b3b337`](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695700504) also passed. [Edition 2024](edition-2024.md#exclusions-blocking-a-full-2024-claim) has a tested subset, including option-only imports in a [compiled Rust consumer backed by the candidate archive](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/edition-2024-import-option-20261207/README.md). Repeated/map CLOSED enums and full typed extensions remain open. Google's unmodified Rust generator output has [separate, experimental runtime support](upb.md). |
| Is the native gRPC-over-HTTP/2 kernel fully qualified? | Full qualification remains open. Eight local client probes cover resets, GOAWAY, PING, concurrent streams and DATA padding. The original upstream runner for those client cases is still unrun. Against the native server, the original Go probes passed five of six framing cases and zero of three TLS cases. The [interop registry](../tests/interop/README.md) explains runner limitations and independent checks. Protocol references are [RFC 9113](https://www.rfc-editor.org/rfc/rfc9113.html) and the [gRPC wire protocol](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md). |
| Can a Tonic or Prost application use it? | Applications can keep Prost messages with native gRPC, or keep Tonic with pbrs messages. Generated pbrs messages expose accessor methods and their own Rust traits. The [migration guide](guides/comparison.md#choose-a-migration-path) shows both integration paths. Native client and server passed the pinned [grpc-go](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701534) and [C++](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701101) interop jobs on `9b3b337`. The [gRFC inventory](grfc.md) tracks remaining gaps, such as streaming hedges and three [xDS features](grfc.md#known-xds-gaps). |
| Where does it beat Tonic or Prost? | At `754d694`, pbrs won [70 of 140 comparisons](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/readme-20261214/README.md) in all three runs. Twelve reached 2× and seven reached 3×. Prost won 60, and 10 varied. Native dynamic parse/edit/encode took 397 ns against 770 ns for `prost-reflect` on one small message. Parse/read took 317 ns against 303 ns. The matched gRPC endpoint results below include both gains and losses. [Codec results and replay](scoreboard.md#generated-bindings-and-reflection) · [Reflection](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/reflection-person-20261207/README.md) · [December 16 endpoint matrix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-endpoints-20261216/README.md) |

On the December 7 candidate, gRPC-Go passed all 42 standard interop cases and
four compression cases. Its matrix marks eight additional compression cases
unsupported. The C++ job passed 36 of 36 cases. The same Go job passed eight
local HTTP/2 client probes and two local server probes. Its separate attempt
to run the original upstream Go server probes recorded two cases as unrun
because the runner lacked the expected clean grpc/grpc revision.
[gRPC-Go job and probe reports](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701534)
· [C++ results](https://github.com/mingley/pure-protobuf/actions/runs/47838504760/job/146695701101)

**Isolating the server.** The [December 3 plaintext TCP screen](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-matched-endpoints-20261203/README.md)
completed 524,288 RPCs on `bc4f20bc` across four native/Tonic endpoint
pairings, all using Prost 0.14.4 and 1 KiB payloads. With the native client
fixed, replacing the Tonic server with the native server yielded 1.50× the
unary throughput but 0.80× the four-message server-stream throughput and
1.88× its p99 latency. The server-stream throughput loss appeared in all four
blocks. With the Tonic client fixed, the server-stream throughput ratio
ranged from 0.87× to 1.15×.

In a second six-block comparison with 4 KiB of total response payload, the
native server reached 0.90× Tonic throughput at four replies and 0.74× at
sixteen, with the native client held fixed. The four-reply native server made
20.45 allocations per RPC against Tonic's 45.23, but its paired median p99
was 1.75× Tonic's. A frame trace identifies separate initial and trailing
header writes as a candidate for investigation.
[Measurements, traces and reproduction](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-stream-shapes-20261203/README.md)

At the native writer's 4,096-byte DATA threshold, a matched experiment
sent the same four replies through two routes in one server binary. Copying
the final frame let the server send its trailing status with DATA on all 32
traced streams and cut socket writes from 99 to 66. At 1,024 offered RPCs/s,
copying increased completion p99 in two of four blocks and lowered estimated
server CPU per RPC in all three complete pairs. Both routes used about 17
server allocations per RPC. The shipping writer keeps the chained route.
[Same-payload results, Tonic controls and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-data-chain-boundary-20261207/same-payload/README.md) ·
[Original one-byte boundary comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-data-chain-boundary-20261207/README.md)

At 500 offered RPCs/s with the native client and Prost held fixed, median
first-reply p99 was 2.711 ms against the native server and 2.530 ms against
Tonic. Whole-stream p99 was 2.718 ms and 2.717 ms respectively. The client
admitted 9,994 of 10,000 offers against native and all 10,000 against Tonic.
All admitted calls completed. Generator lag affected the scheduled-arrival
clocks, and the order of the first-reply tails varied across the five pairs.
[Per-cell latency, CPU and replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-first-reply-20261207/README.md)

With 200 offers per second and three 10 ms application pauses per stream,
the native server's whole-stream p50/p99 was 34.73/36.81 ms. Tonic's was
34.15/83.83 ms. These are medians of three cell percentiles. Across the
paced and burst controls, all 6,144 calls completed and the fixed native
client validated all 24,576 replies. The client and server shared two
logical CPUs. Generator lag varied across pairings, and peak throughput
requires a separate load test. [Settings, CPU and all 12 cells](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-paced-replies-20261207/README.md)

**Choosing nested-message storage.** On a [depth-eight recursive fixture](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/nested-read-20261203/README.md),
default pbrs took 107 ns to decode and read the root, versus 178 ns for Prost.
Reading every level took 482 ns with default pbrs, 164 ns with eager owned
fields and 173 ns with Prost. Choose storage using your application's mix of
partial and full reads. The [work queue](../TODO.md) also keeps shallow
messages, parse-only costs and generated binary size as controls.

## Compatibility

| Check | Result |
|---|---|
| Protobuf parse and merge against prost 0.14.4 | 652 of 654 proto3 operations agree. The other two use the same wrong-wire-type input. |
| Missing proto2 required field | pbrs rejects it; prost accepts it. |
| Generated consumers | Base roundtrips and configured naming, type-URL, Any, enum and attribute controls pass against pinned Prost; see the [consumer guide](../tests/proof/codegen_parity/README.md) for exact cases. |
| Selective source comments | [15 compiled consumers](../tests/proof/comment_selectors/README.md) compare imported/nested/message/field/enum selectors and wire values with Prost 0.14.4. Builder/plugin/FDS, reset and parallel controls pass; three RPC modes have source-only comment checks. |
| Field view accessor names | [25 schema cases](../tests/proof/field_views/README.md) compile accessor APIs and exchange values with Prost 0.14.4 in lazy, owned, safe and owned+safe profiles; valid existing APIs keep their names. |
| RPC service names and aliases | [55 names](../tests/proof/rpc_names/README.md) compile in native, Tonic, compat and prost-native output: 220 consumers, 12 strict aliases, 61 native/adapter alias controls and a pinned Tonic reference. |
| Selected ordered maps | [24 consumer groups](../tests/proof/ordered_maps/README.md), 18 pinned Prost selector comparisons and four parent JSON checks cover real unique ordered storage. Older lazy ancestors retain their documented raw-wire behavior. |
| Reflected closed-enum maps | After `f1677ea`, [parse and merge tests](../tests/dynamic.rs) check that an unknown value for an existing key preserves the typed map and the original rejected entry. Duplicate value tags have [peer-specific semantics](edition-2024.md#exclusions-blocking-a-full-2024-claim). |
| Nested map JSON | [Resolved-descriptor tests](../tests/json_nested_descriptors.rs) cover recursive/imported maps, all parent containers, required validation and descriptor fallback. |
| Selected boxed fields | Selected, default and global-owned consumers each pass eight groups; 18 message-field selector placement controls compare with Prost 0.14.4. |
| Selected bytes storage | [Consumer controls](../tests/proof/codegen_parity/bytes.md) compare selectors, values and shared/borrowed input with Prost 0.14.4 in selected, owned and forbid-unsafe profiles. Old eager-parent copying and format-generation limits remain explicit. |
| Generated forbid-unsafe policy | Twelve checks pass across lazy, owned and boxed consumers; the ordinary generated profile fails the intentional forbid-unsafe control. Runtime dependencies keep their own unsafe implementations. |
| Local TCP source address | Native endpoints can select a source IP with an OS-assigned port or clear the bind. [Transport policy tests](../pbrs-grpc/tests/transport_policies.rs) check the address observed by the IPv4/IPv6 peer and exercise Tonic's equivalent endpoint option. |
| Endpoint URI origins | [Public tests](../pbrs-grpc/tests/endpoint_origin.rs) cover direct and balanced native and Tonic URI routing, all four call shapes, TLS/SNI and clone overrides. |
| Balanced endpoint authority | [Public tests](../pbrs-grpc/tests/balance_executors.rs) cover selected URI authority, all four native and opaque Tonic call shapes, clone overrides, retries, hedges, health, binary logs and endpoint replacement. After `f1677ea`, plaintext balanced endpoints accept DNS names and re-dial by name. TCP, HTTP CONNECT, and Channelz tests check the logical target and connected peer. Balanced TLS remains open. |
| Embedded, alloc-only runtime | The [concrete consumer](../tests/proof/alloc_runtime/README.md) builds five native profiles and Prost 0.14.4 messages for `thumbv7em-none-eabi`, with separate std host codegen. Host functional checks explicitly enable std; firmware execution remains unverified. |
| gRPC message presence against tonic 0.14.6 | All 18 raw-wire comparisons pass after the repair. |
| Existing mixed-peer suite | All 41 tests pass after restoring native connection information in the tonic service adapter. |

A wrong wire type for a known field is preserved as unknown by pbrs and
rejected by prost. Missing required-field handling also differs. These are
measured policy differences, not evidence that pbrs should abandon protobuf
conformance to imitate prost.

Default `Map` removal deletes the key completely, including earlier parsed
duplicates, as Google's runtimes do. Maps with 16 or more entries use a hash
index for lookup, insertion and removal. Removing from one moves the last entry
into the gap, so the order of the remaining entries is unspecified.
The [earlier removal record](evidence/map-removal-20261106/README.md) measures
the previous duplicate-preserving storage.
Selected `TreeMap` fields store one value per key and remove that key completely;
see the [ordered-map guide](guides/maps.md) for generation and wire boundaries.

The native transport now supports configurable TCP_NODELAY, client idle
keepalive policy and custom connection-driver executors. The
[transport guide](guides/transport-controls.md) explains defaults and scope.
Executor selection does not replace Tokio I/O, timers or helper tasks. Static
and watched balance helpers preserve per-URI executors, including URI aliases
of one socket, and drain replaced connections. `Endpoint::balance_keyed` adds
and removes endpoints by key. Each RPC attempt uses the selected endpoint's logical origin
when configured. Otherwise it uses the endpoint URI's authority and the
transport scheme. `Channel::origin` pins the clone's authority while preserving
the selected scheme. Background health Watches use the endpoint's dial
authority and transport scheme;
channel getters and client call labels retain the configured channel context.
`Endpoint::origin(Uri)` sets logical request scheme and authority while
preserving dialing, TLS and interceptor security context. Its path and query
are ignored. `Channel::request_scheme()` reports the configured scheme before
selection, which is the transport scheme for balanced channels.

Code generation supports `enable_type_names`, `type_name_domain` and
`retain_enum_prefix`, with configured behavior checked against Prost. Shared
well-known `Any` messages support typed `from_msg` and `to_msg` conversion.
Attribute selectors support global, qualified-prefix and relative-suffix
matching, including fields placed in cold storage. A generated-code control
compares 13 field selectors with Prost 0.14.4; see the
[codegen guide](guides/codegen.md) for the pbrs storage limits.
Enum values named `SELF` use Prost's legal `Self_` spelling. Type naming
reserves generated view and mutator names, rechecks repeated parent prefixes,
and shares nested aliases with imported paths. Lazy, owned and explicitly
mapped external consumers pass the focused collision controls; the
[naming guide](guides/codegen.md#generated-names-and-regeneration) explains
regeneration and the remaining module-name limits.
Generator-owned types, traits and value constructors use qualified paths. The
[namespace consumer](../tests/proof/namespace_symbols/README.md) checks 34
message names and enum names `Some`, `None`, `Ok` and `Err` in four
storage/default profiles with four runtime paths. It covers lowercase
`pbrs`/`std`/`core` shadows while preserving explicit user paths and
attribute/documentation literals. A separate
[RPC consumer](../tests/proof/rpc_names/README.md) checks framework and generic
name collisions in all four stub modes without renaming service identifiers.

`Config::boxed(path)` constructs selected singular children during parsing
while preserving pbrs accessors. Repeated and map fields retain their storage;
imported child types retain their generated profile. The
[selected-field guide](guides/codegen.md#box-selected-nested-fields) explains
selectors and the forwarding tradeoff. `safe_message_defaults(true)` lets
generated bindings compile under `#![forbid(unsafe_code)]`; it remains
opt-in and does not remove unsafe code from runtime dependencies. The
[consumer proof](../tests/proof/safe_defaults/README.md) covers its behavior.

[`Config::bytes(paths)`](guides/bytes.md) selects eager `ProtoBytes` storage
and adds shared getters. Borrowed singular getters stay `&[u8]`; shared getters
return owned handles. The guide explains input retention and the limits of
regenerating only child messages.

[`Config::btree_map(paths)`](guides/maps.md) selects ordered storage and makes
newly generated singular ancestor paths eager. Separately generated or explicit
lazy wrappers can still forward their original wire until mutation; their
typed child views do not rewrite that cache.

The [alloc-only guide](guides/alloc-only.md) covers the explicit runtime and
generation options. Legacy no-default builds retain std; enabling `std` wins
over `alloc-only`. Reflection, formats, transports and the `rust_out` ABI remain
std-only. HTTP/1.1 gRPC-Web is available through the documented Tower/Hyper recipe.

At `bc8cec38`, pinned protobuf 35.1 conformance passed for clean default
bindings and a fresh owned-binding overlay, through Edition 2023. The
[October 29 record](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/runtime-and-codegen-20261029/README.md) explains
the two source scopes.

At `71422f00`, both lazy and owned bindings passed the pinned protobuf 35.1
binary/JSON and text conformance suite through maximum Edition 2023. The
[October 27 record](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/decode-and-map-speed-20261027/README.md) retains fresh
isolated owned regeneration at `71422f00`. Its full workspace run passes 3,968
tests with nine existing ignores. Seven of 13 default bindings change for the
new lazy decoder; the remaining six are unchanged and the drift check passes.

Final transport source `6d1336e0` passes 3,980 all-feature workspace tests
with zero failures and nine existing ignores, plus fresh mixed-peer, native
and Tower Rust 1.85, default conformance and regeneration checks. The isolated
owned-conformance source remains `71422f00`; the core source is unchanged.

The [comparison guide](guides/comparison.md) covers the broader migration
surface. Passing a finite corpus establishes its tested behavior; it cannot
establish every possible schema, API or wire input.

## Performance

At `71422f00`, lazy depth-64 parse/read/drop falls from 28,300 to 3,968 ns in
this comparison, but still costs 2.339 times Prost's paired CPU. Mixed-message
full reads have paired pbrs/Prost ratios of 0.909 for lazy and 0.991 for owned
storage. Owned parse/read wins 15 of 16 median rows, with depth-64 parsing near
parity at 1.004. All 16 encoding holdouts favor pbrs.

Warm unique-map iteration at 256 entries falls from 1,943 to 94 ns, versus
253 ns for standard HashMap. Only the full unique-map rows at 16, 64 and 256
entries beat that control; small and duplicate-heavy maps remain losses.
The corrected generator timer shows six of six canonical debug rows and four
of six release rows below Prost. Small release generation remains slower,
output remains much larger, and downstream build costs are unmeasured for this
source. Streaming scheduling and some transport allocation costs also remain
open. See [benchmarks](benchmarks.md#latest-runtime-and-generator-results-october-27)
for the October 27 tables and [raw evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/decode-and-map-speed-20261027/README.md)
for every row and rejected prototype.

The earlier map and nested-message results below describe their pinned sources.

The earlier map-only comparison against `77f361eb` improves all 42 warm typed
iteration rows. Collection uses 11.1–44.2% less CPU. Full mixed-message reads
remove one allocation and 128 requested bytes in both storage profiles. Lazy
read CPU improves 3.62%; owned read CPU regresses 5.85%, and owned parsing
regresses 16.3%. Sparse reads regress about 20%. Large-map iteration also
remains slower than the standard HashMap representation used by Prost. See
[benchmarks](benchmarks.md#typed-map-iteration-october-27) for the table and
measurement scope. Allocation reductions do not establish a CPU improvement.

The earlier server and nested-message results below describe their pinned
source in the performance-fixes record.

The server now coalesces wakes that arrive while its connection task is
running. A bounded number of local polls can make progress before rescheduling;
Tokio's cooperative budget still limits work. This removes redundant scheduler
round trips without changing codecs or handlers.

| Same-Prost-codec work | Native server before | Native server after | Median paired CPU change |
|---|---:|---:|---:|
| 1 KiB unary RPC | 45 µs/RPC | 23.5 µs/RPC | −54.8% |
| 64 × 1 KiB pipeline RPC | 270 µs/RPC | 200 µs/RPC | −28.0% |

Five before/after pairs complete 1,890,000 RPCs with no terminal errors. Fresh
tonic controls have a unary server median of 32.5 µs/RPC; the paired
native/tonic ratio is 0.723, with one pair above one. The client before/after
result is inconclusive. Paired changes differ from ratios of displayed medians.
These shared-host measurements establish a local improvement, not a ranking.

For nested messages, choose storage when generating code:

- The default lazy profile validates child wire during parsing and constructs
  child messages on access. It is useful for partial reads and forwarding
  messages unchanged, including cached encoding.
- `Config::owned_message_fields(true)` constructs singular children during
  parsing. Reading the resulting tree avoids repeated descendant validation.
  Use it when applications read or mutate most of a nested tree. Imported
  message types keep the profile with which they were generated.

| Parse, read and drop | Default lazy CPU | Owned CPU | Prost CPU | Paired owned/prost |
|---|---:|---:|---:|---:|
| 8-level message | 660 ns | 130 ns | 144 ns | 0.902 |
| 64-level message | 29,925 ns | 1,523 ns | 1,594 ns | 0.963 |
| Mixed RPC-shaped message | 908 ns | 906 ns | 860 ns | 1.053 |

The deep-64 owned read is about 19.6 times faster than the lazy read in
this comparison. It requests 1,512 allocation bytes versus lazy's 5,344 and
Prost's 1,008. Parsing alone does more work up front: deep-64 owned CPU is
1,441 ns versus lazy's 809 ns. The mixed-message full read loses to
Prost at that source pin. These are five randomized process pairs per row, using separate CPU
and allocation builds; the complete record includes every fixture and repeat.

Encoding favors the default layout for these nested fixtures. At depth 64,
owned first encode costs 567 ns versus lazy's 26 ns and Prost's 6,831 ns;
owned cached encode costs 329 ns versus 30 ns and 6,750 ns. The owned profile
also allocates the full tree during a partial read. These tradeoffs are why
the default remains lazy.

The [codegen guide](guides/codegen.md#owned-nested-message-fields) shows the
builder and plugin options. Owned messages use a compact size cache; very
large sizes are recomputed rather than truncated. This does not impose a
message-size limit. The original owned-profile addition preserved default
generated output; the later lazy-decoder path requires regeneration.

The [complete performance record](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/performance-fixes-20261027/README.md)
separates parsing, full and partial reads, encoding, requested allocation bytes
and endpoint CPU. It retains slower cases and rejected experiments. The
[original audit](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/parity-proof-20261027/README.md) explains why lazy
read-all traversal is expensive: a 64-node chain revalidates 2,016 descendant
nodes before materialization. The owned profile avoids that traversal; it does
not change the default lazy layout.

The compatibility audit checks generated behavior. The latest corrected
generator comparison measures CLI elapsed time, while consumer build speed
remains unmeasured for that source. The [earlier codegen matrix](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb09-codegen-matrix.md) retains
build-cost losses; it does not establish a ranking for the current generator.
A follow-up output-buffer experiment reduced peak RSS but increased CPU in all
six measured generator cases, so it was rejected.

These measurements ran on one shared x86_64 VM. A scoped leadership claim
needs matched competitors, workloads, resources, successful calls and repeated
measurements on controlled hosts. The [benchmark contract](benchmark-contract.md)
defines those requirements. Comparing against tonic and prost alone cannot
establish leadership over other implementations.

## Reproduce and check claims

The [test index](../tests/proof/README.md) links the pinned consumers and commands.
The default protobuf differential command fails because the strict behavior
claim has counterexamples. Its explicit known-differences mode passes only
when exactly those counterexamples recur and the remaining cases agree.
The [parity audit workflow](../.github/workflows/parity.yml) runs that regression
check; green means the audit reproduced its results, including the gaps.

The [RPC CPU preflight](../tests/proof/ranking/README.md) checks raw comparative
campaigns and recomputes intervals. It rejects omitted required peers,
insufficient samples, changed sources/settings and incomplete calls. Its 13
tests include misleading winner labels, measured losses and synthetic data.
A numerical preflight cannot certify host isolation or honest measurements;
independent campaign review remains necessary.
