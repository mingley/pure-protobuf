# Public adoption corpora

This standalone consumer qualifies the SB-26 schemas and complete read walks.
The [matrix contract](../ADOPTION.md) defines the later timing workloads.
Every fixture is synthetic. There are no private schemas or captured payloads.

Build prerequisites are Rust 1.88+, an ordinary `protoc` compatible with
prost-build 0.14, and the existing pbrs source tree. This consumer does not
require Google's Rust/upb compiler or the repository's pinned conformance
checkout. Its reviewed manifest reuses pbrs, prost/prost-build 0.14 and
serde_json from the established benchmark graphs; the lockfile resolves prost
0.14.4. Shipping manifests and default graphs are unchanged.

```sh
# Reproduce schemas and generated fixture/field-walk source (Python + rustfmt).
python3 bench/devloop/adoption/generate.py
python3 bench/devloop/adoption/generate.py --check

# Compile both generators' actual messages, including twenty options files.
cargo test --locked --manifest-path bench/devloop/adoption/Cargo.toml
cargo clippy --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --all-targets -- -D warnings

# Run all equality/read checks and emit the deterministic inventory JSON.
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --bin inventory

# Qualify all fresh/decode/read-all/fully-read-clone cell implementations.
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --bin codec-inventory
```

Use an external `CARGO_TARGET_DIR` when building this excluded consumer.
Generated pbrs/prost messages remain in Cargo's output directory. Native
application files keep their flat include layout and explicitly map Google
types to `native_google::protobuf`; prost keeps `google::protobuf`. The build
script generates native Any and descriptor types once from the application
descriptor sets, so Any reflection retains the synthetic Payload schema.
`native::Any`, `native::AnyView` and `native::AnyMut` remain compatibility aliases.
The fixture
script generates the wide schema, its two independent field walks and the
options schemas/tests; their checked-in outputs must only change through that
script. `--check` also verifies formatting using the installed rustfmt, whose
version is recorded in qualification evidence.

## Actual mixed-runtime bridge qualification

The optional `bridge` feature adds the existing `protobuf-tonic` path adapter
to this benchmark consumer. It is off by default; ordinary builds keep the
original dependency graph. Its `bridge-inventory` binary requires that feature:

```sh
cargo test --locked --manifest-path bench/devloop/adoption/Cargo.toml --features bridge
cargo clippy --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --features bridge --all-targets -- -D warnings
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --features bridge --bin bridge-inventory
```

`bridge::CELLS` registers 336 conversion definitions: all 64 runtime specimens
plus the twenty generated public option records, each in both directions and
with API-only/read-all modes. Both modes call the actual
`protobuf_tonic::prost_to_pbrs` or `pbrs_to_prost` function, consume the owned
target and drop it before returning. Read-all additionally consumes every target
field and nested Any payload. Sources are fully read during preparation; these
definitions describe conversions from prepared sources, without charging fresh
fixture construction inside a conversion operation.

Preparation exercises both actual API round trips, independent ordinary decoding,
full equality and complete read checksums. Generated option walks distinguish
absent fields from every explicitly present default; their sixteen-field recipes
match the existing option fixtures. The existing schemas, recipes, 512 codec
definitions and 512 RPC definitions remain unchanged.

Wire qualification records the common fixture and the actual source encoder's
separate bytes, lengths and fingerprints, plus target re-encoded wire. The combined
input identity binds future N/2N/replay checks to the actual API source wire.
Map preparation may stabilize the common fixture only. Every timed conversion
retains the API's own serialization, including prost's process-dependent HashMap
order and pbrs's existing default-entry bytes. All maps receive semantic coverage,
but their twelve cost definitions remain blocked for qualified timing.
`BridgeCase::require_timing_qualification` rejects them explicitly.

The inventory executes the conversion definitions as a correctness check. It
reports numeric costs and instructions as `not_run`; it does not add standalone
codec totals or count buffer allocations by inspection. TC32b owns parent devloop
registration and the existing exact allocation/N2N collector measurements.

There are 64 inventory specimens: 48 recursive queries, three entity lists,
ten sparse presence patterns and three map sizes. Full equality is checked by
decoding pbrs's wire output into the independent generated prost type. Two
separate field walks must also agree. Map byte order may differ; equality and
read checksums are independent of map iteration order. Every byte of strings
and bytes is consumed. Any values are also decoded as the generated public
Payload type and all their inner fields are consumed by both codecs.

Codec and RPC preparation now sorts complete top-level map-entry wire chunks
for the three frozen, unique-key `MapHeavy` specimens. This preserves every
entry byte, encoded length and decoded value while giving independent
processes the same input order. Other repeated fields retain their order.
The shipping serializers and prost's `HashMap` remain unchanged; this helper
is not a general protobuf canonicalization policy. Codec qualification emits
a portable FNV-1a input fingerprint, which identifies inputs rather than
providing a cryptographic integrity check. The parent requires matching
fingerprints across N/2N children, repeats and new report comparisons.

Historical map instruction reports used randomized common-wire ordering.
Replaying the same original binary changed 512-entry decode by −22.05% and
read-all by +7.80%; those reports cannot qualify a map optimization against
the 1% control rule. Historical artifacts and their source pins are retained.
Allocation counts and semantic checks are separate evidence. SB-31 owns the
reproducibility repair and replay measurements; shipping map changes remain
subject to the unchanged performance and equal-wire gates.

The corpus test `map_input_bytes_match_independent_processes` compares complete
8/64/512-entry input bytes in twelve fresh processes, each with an independent
HashMap seed. Collector tests also parse legacy reports and reject missing or
unequal fingerprints in new comparisons. For auditable replay measurements,
`capture-callgrind.py` can wrap the real Valgrind executable and retain each
N/2N child's complete stderr and JSON without changing its arguments or result.
Set `PBRS_REPLAY_VALGRIND` to the real executable and `PBRS_REPLAY_RAW` to the
JSONL destination, then put a symlink named `valgrind` to this executable first
on `PATH`. [SB-31 evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb-31.md) records the pinned
binary, commands, same-binary replay deltas and remaining measurement limits.

The tests cover all sparse fields with explicitly present defaults, every
typed oneof's present default, exact query depths, all predicate kinds,
modified bytes in the last entity and changed/reordered map entries. Every
options-file consumer also cross-decodes all sixteen fields. Compiling and
testing these fixtures establishes semantic equivalence, not a performance
result. SB-26b still owns the registered codec/RPC measurements, cold first RPC,
codegen/check timings and P1-P5 baseline. See [evidence](evidence/qualification.json).

SB-26c adds 512 separately named codec cells in `workloads::CELLS`, generated
from the 64-specimen contract by the same fixture script. Native fresh
constructors populate generated messages directly. Each codec constructs and
encodes its own Any Payload, computing non-data wire size with its own size
API before allocating the exact-length data field. Both recipes produce the
previously qualified bytes/values. Preparation checks full fresh/decode/clone
equality and every read checksum; the additional test also executes every
cell. Fresh encoding of map messages produces four extra bytes in pbrs for
default-valued entries. Both lengths are retained, and decoded values agree.

The parent devloop harness uses these operations with its existing exact
allocator and N/2N instruction collector. Its broader comparator graph still
requires genuine pinned `protoc 35.1` with Google's Rust generator. On macOS,
`/opt/homebrew/bin/bash scripts/devloop-linux.sh` can build that toolchain and
run the collector in Linux; use Bash 4+ for the wrapper's empty arrays under
`set -u`. Missing instruction counters remain unavailable measurements.
When the existing pinned source checkout is present, both fixture generators
receive its well-known-type include directory; this also supports protoc
built from source without an installed include directory. The standalone
consumer still works with an ordinary installed compiler and no checkout.

After building the parent release binary, `bash
bench/devloop/adoption/measure.sh` runs all 512 cells at the frozen initial
N=16 and three repeats. Set `PBRS_ADOPTION_DEVLOOP_BIN` for a different
target directory and `PBRS_ADOPTION_OUT` for the eight 64-cell reports. The
runner uses the parent's collector, with its unchanged preparation, warmup,
allocator, missing-counter states and N/2N protocol. On Linux use the pinned
image/toolchain recorded with the result. The reports include every variant;
the runner stops on a failed cell and preserves completed earlier reports.
The [codec inventory](evidence/codec-inventory.json) and
[qualification](evidence/codec-qualification.json) retain the operation checks;
the allocation/instruction matrix remains separate SB-26c evidence.
The [combined codec baseline](evidence/codec-baseline.json) and
[measurement record](evidence/codec-measurement.json) now retain all 512
measured cells, eight original reports and 256 comparisons. Run
`python3 bench/devloop/adoption/check-evidence.py` to audit report hashes,
coverage, raw/combined row equality, ratios and target counts without changing
the artifacts. P1/P2 remain unmet in this instrumented dev-loop diagnostic;
The complete RPC matrix, startup and codegen measurement remain open.

## RPC fixture qualification

SB-26d's `rpc-inventory` binary qualifies 64 RPC specimens for unary
and four-message server streaming before transport timing. Both request
templates are decoded from the same prost wire, completely read and cloned
per RPC; fresh construction remains a separate codec operation. The oracle
checks full decoded equality, complete reads and request/response byte counts,
including response clones. Run it with the ordinary compiler and retain JSON:

```sh
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --bin rpc-inventory
```

The historical [RPC inventory](evidence/rpc-inventory.json) records three
blocked map specimens: pbrs emitted four extra bytes for a default-valued map
key and value, even after parsing the common prost wire. The current RPC-only
fixture replaces those two defaults with nonzero values while retaining map
cardinality and full-value checks. The original codec corpus still includes
the defaults. All 64 current RPC specimens pass the equal-length gate; a
length mismatch still fails timing preflight. The collector uses the separate
[current inventory](evidence/rpc-inventory-equal-wire.json), bound to its
source revision, and the historical inventory stays intact. This is a changed
workload, so new map results are not directly comparable to the historical
blocked cells.

### Compare default map entries

To see why the original maps failed qualification, run the same command
with `--map-defaults`. This mode sends no RPCs.

```sh
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --bin rpc-inventory -- --map-defaults
cargo test --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --test map_defaults
```

The test asks `protoc` to decode each binding’s bytes, then re-encode
the Prost result. With `protoc` 35.1 the six single entries match the
pbrs encoding. This check leaves both workload inventories unchanged.

- In `fixtures`, compare `original` with `current` for each size. Within
  each report `request_bytes` is the Prost length and `native_request_bytes`
  is the pbrs length. The original maps differ by four bytes. Check
  `request_read_checksum` before comparing workloads. The native lengths
  alone cannot tell the two fixtures apart.
- In `wire_hex`, compare the same single entry across both codecs. For
  example, `0a00` preserves an entry with an empty key and a zero value.
  The [annotated examples](../../../docs/decisions/map-entry-wire-parity.md#which-bytes-differ)
  also cover empty messages and a oneof explicitly set to `false`.

### Compare transports on the original maps

Use `map-transports` to hold the codec fixed while switching both loopback
endpoints between native gRPC and Tonic. The original zero key and zero
value stay in the request. Each of the 12 rows pairs two transports with
one codec, one map size and one response shape (unary or four replies).

```sh
cargo test --locked --manifest-path bench/devloop/Cargo.toml \
  --bin devloop adoption_rpc::map_transports
cargo build --locked --release --manifest-path bench/devloop/Cargo.toml \
  --bin devloop --target-dir target/devloop
target/devloop/release/devloop map-transports
target/devloop/release/devloop map-transports --iters 100 > map-transports.json
```

Without `--iters` the command checks real replies and returns `samples: null`.
With a positive count, each sample gets a fresh two-worker runtime, a
full-value preflight, 100 warmup calls and the requested number of measured
calls. The handler and caller read every message and verify its checksum.
The samples run native, Tonic, Tonic, native. Each reports total elapsed
nanoseconds, allocations and allocated bytes over the measured calls.

Compare only the transports **within a row**. `input_wire_bytes` and
`input_wire_fingerprint` identify the common Prost input. `request_bytes`
and `response_bytes_per_message` give the selected codec's protobuf lengths.
Map order can vary. The extra four pbrs bytes still exclude these original
fixtures from the cross-codec comparison below. This diagnostic leaves both
inventories and all registered cells unchanged.

### Qualify and measure the RPC matrix

The parent now registers 512 `rpc.adoption` cells. Build its existing release
binary with pinned protoc 35.1, then run the complete qualification/collector:

```sh
python3 bench/devloop/adoption/measure-rpc.py \
  --binary target/devloop/release/devloop --out target/adoption-rpc \
  --qualify-only
python3 bench/devloop/adoption/measure-rpc.py \
  --binary target/devloop/release/devloop --out target/adoption-rpc
```

The runner checks that the registry covers all 512 IDs, exercises actual
network replies for each equal-wire cell, and rejects any byte-count mismatch.
It saves progress before measurements, retains eight per-profile reports and
a combined baseline, and compares every available metric
against tonic/prost without discarding losses. Missing instruction/syscall
tools stay visible in the existing report format. Source/binary/tool pins
and hashes accompany the results. The defaults are N=16 and three repeats;
explicit iteration/repeat overrides are recorded, not silently substituted.
Use `--jobs 3` on a host with sufficient resources to collect independent
reports concurrently; the record retains this setting. Paired N/2N child runs
within each cell remain sequential. Syscall/futex rows include setup and
warmup under the existing collector and remain diagnostics.

Audit a completed output directory without collecting new measurements:

```sh
python3 bench/devloop/adoption/check-rpc-evidence.py target/adoption-rpc
```

The audit checks all 512 qualification states, 488 raw/combined measured rows,
366 comparisons, report hashes and source bindings. It accepts the collector's
flat layout and the checked-in `rpc-raw/` layout. Evidence-only commits may
advance main during collection; every report's commit must retain the pinned
runtime source. A source change invalidates that combination of reports.
The inventory is loaded from the baseline's source commit so later codec
corrections leave historical qualification auditable.

The final [RPC baseline](evidence/rpc-baseline.json) and
[measurement record](evidence/rpc-measurement.json) retain 488 measured cells,
24 blocked map cells, eight raw reports and all 366 comparisons. Runtime
source is `48dff5ec4f13070c9c0930305b3d339273849130`; N=16/2N=32, three repeats,
100-RPC warmup, two Tokio workers and three collectors were used. Both stacks
enable TCP_NODELAY and leave TCP keepalive unset. RPC allocation metrics are
medians of exact per-run counts. Audit the checked-in artifacts with:

```sh
python3 bench/devloop/adoption/check-rpc-evidence.py \
  bench/devloop/adoption/evidence
```

The eligible RPC floor is unmet: 286/366 instruction and 217/366 allocation
losses against tonic/prost. Neither native profile meets either proposed P3
margin on any of its 122 measured pairs. The
[evidence summary](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sb-26.md) retains every corpus's
cost ranges and limits. These historical results do not include measurements
of the revised map fixture and do not close the parent program or establish
native latency.
