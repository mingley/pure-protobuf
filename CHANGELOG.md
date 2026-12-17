# Changelog

## Unreleased

- Generated parsers can now share [large packed fixed-width fields](docs/evidence/packed-fixed-shared/README.md)
  with `parse_bytes` input. Parsing and summing 64 KiB of shared fixed32
  dropped from 4.22 to 2.93 µs of local CPU. Sharing can keep a larger
  backing allocation alive. Upgrade the runtime with regenerated bindings.
- The Google Rust kernel now specializes [adjacent repeated bytes](docs/evidence/kernel-neighbor-copies/README.md)
  and strings during deep clone. With 512 pairs of eight-byte values,
  local CPU fell from 19.04 to 17.49 µs on glibc. C upb took 6.54 µs.
  Distinct strings still require individual buffers.
- A single gRPC service now skips the interceptor if
  [synchronous header logging](docs/evidence/sv-09h/README.md) consumes
  the remaining deadline, matching router behavior.
- pbrs-grpc now honors a [timeout copied by an interceptor](docs/evidence/sv-09g/README.md)
  even when no other header changes. Both single services and routers
  measure the copied timeout from the current request's arrival and
  keep any earlier deadline.
- The Google-generated Rust kernel now specializes short copies in large
  repeated byte and string clones. For [1,024 distinct eight-byte values](docs/evidence/kernel-short-payloads/README.md),
  median local CPU fell from 30.34 to 27.46 µs on glibc and from
  18.93 to 15.59 µs on jemalloc. C upb still led at 6.55 and 6.78 µs.
  Heap requests were unchanged. The measured x86-64 function saves
  two additional registers, adding 16 bytes to its stack frame.
- Google-generated Rust bindings keep repeated byte and string values
  shared across occasional new labels. In a [local 32-label benchmark](docs/evidence/kernel-dictionary-clones/README.md),
  parse CPU fell from 21.28 to 4.99 µs and deep clone CPU from 34.83 to
  4.05 µs. Distinct values still trail C upb. The earlier empty clone
  slowdown [did not repeat consistently](docs/evidence/kernel-empty-clone-control/README.md).
- pbrs-grpc now records the original deadline when it accepts a request.
  Interceptors can still shorten it. [Server instruction counts](docs/evidence/sv-09f/README.md)
  fell 2.12–6.61% on six calls with a five-second timeout. Throughput
  and latency still need a separate comparison.
- Large Google-generated message clones can now share equal neighboring
  byte strings within the copy. For [512 adjacent pairs](docs/evidence/kernel-payload-lifetime/README.md)
  allocation requests fell from 1,032 to 520 and local CPU time fell from
  30.39 to 19.17 µs. C upb took 6.60 µs. Edits remain independent, including
  when cloning a second time after dropping the source.
- Google-generated Rust messages now group owned byte and string headers
  during large independent clones. For [1,024 distinct values](docs/evidence/kernel-distinct-payloads/README.md),
  allocation requests fell from 1,158 to 1,032 and local clone-and-drop
  CPU fell from 36.20 to 30.51 µs. C upb took 6.63 µs.
  Each copied buffer stays independent after source edits and arena fusion.
- The native packed `uint32` encoder constructs its initial buffer
  directly when writing to a fresh vector. For a [first write after
  appending](docs/evidence/sx-packed-mutation/README.md), median elapsed
  time fell 5.19% on slice input and 4.91% on shared input. Including
  clone, append and drop, Prost still led on CPU.

- Google-generated Rust messages now batch repeated byte and string
  headers across isolated empty values. With [every eighth value empty](docs/evidence/kernel-split-values/README.md),
  parsing and dropping 1,024 values used 1,031 allocation requests
  instead of 1,815. Local CPU time fell from 53.19 to 20.63 µs.
  C upb took 10.05 µs. Empty values remain editable after arena fusion.
- The Google-generated Rust kernel now reuses independently copied
  headers for repeated bytes and strings. In [two local builds](docs/evidence/kernel-independent-bytes/README.md),
  cloning 1,024 eight-byte values cycling through 26 payloads fell
  from 35.84 to 3.36 µs of CPU. All-distinct values still took
  36.06 µs vs 6.53 µs for C upb. The temporary lookup table
  uses 4 KiB on 64-bit targets. Public field types stay unchanged.
- Scalar clones check groups of eight before copying. [Cloning 256
  fixed64 values](docs/evidence/kernel-independent-bytes/table.md)
  took 183 ns vs 220 ns before. Empty runs can copy the shared
  static header. Clones remain independently editable after source drop.

- The Google-generated Rust kernel now reuses immutable headers for
  exact matches in long repeated string and byte runs and scans empty
  values in blocks. On [1,024 eight-byte values](docs/evidence/kernel-byte-payloads/README.md),
  parse CPU fell from 25.0 to 5.7 µs with 26 distinct payloads and from
  24.7 to 22.8 µs with all values distinct.
- Deep clones bulk-copy scalar arrays and group owned byte headers.
  [Cloning 256 fixed64 values](docs/evidence/kernel-byte-payloads/table.md)
  fell from 761 to 222 ns of CPU. Some small clones took longer,
  including a single 512-byte value.

- The Google-generated Rust kernel groups repeated byte and string headers
  and avoids allocating a separate vector to own arrays. In [two local
  builds](docs/evidence/kernel-array-owner/README.md), parsing 1,024 empty
  values used 6 allocations instead of 15. Parsing 1,024 eight-byte values
  took 26.5 µs, down from 61.6 µs. Direct C upb took 10.3 µs.
- `pbrs-grpc` reuses the effective timeout during dispatch and preserves
  deadline checks around interceptors. With a five-second client deadline,
  a [loopback profile](docs/evidence/sv-09e/README.md) counted 3.52% fewer
  server instructions on unary calls through `Server::new`.

- The Google-generated Rust kernel writes packed integers and enums
  directly into the output buffer. In a [local comparison](docs/evidence/kernel-packed-writes/int64-size/README.md)
  with 120 int64s, allocation requests fell from seven to one and CPU
  time fell from 337 to 297 ns. Mixed messages still trailed C upb.
- `serialized_len()` skips empty collections and handles packed int64
  values directly. [Sizing 120 values](docs/evidence/kernel-packed-writes/int64-size/README.md#size-without-writing)
  took 131 ns per call in batches, down from 204 ns at `b4c4ea1`. The
  [earlier change](docs/evidence/kernel-packed-writes/item-size/README.md)
  reduced sizing instructions on all 26 profiled inputs.
- The Google-generated Rust kernel skips empty collection slots when
  writing a message. On a [local test with 256 packed fixed32 values](docs/evidence/kernel-packed-writes/sparse/README.md),
  median write CPU fell from 144 to 127 ns. Reserving the first packed varint field
  also saved one allocation request on 112 of 132 integer inputs.

- The Google-generated Rust kernel now reserves packed integer storage
  once when it can prove the element count. For [256 one-byte int64s](docs/evidence/kernel-packed-decode/short-tail/README.md)
  allocation requests fell from 13 to 7. A malformed merge still
  retains complete values before the error.

- Regenerating with `owned_message_fields(true)` avoids temporary shared
  input views for short children whose strings fit inline. On the
  [SX Nested full read](docs/evidence/sx-inline-strings/README.md),
  local p50 fell from 861.5 to 671 ns. Larger strings keep their
  existing sharing behavior.

- Google-generated Rust bindings now replace a repeated value without
  moving its neighbors. In a [local kernel benchmark](docs/evidence/kernel-indexed-set/README.md),
  changing the first of 256 fixed64 values took 3.55 ns of CPU, down from
  101.25 ns. A checked typed C upb write took 1.63 ns.
  [Editing through one mutable view](docs/evidence/kernel-indexed-set/held/README.md)
  now skips the enum check for primitive fields. Cycling through 256
  fixed64 values took 2.00 ns per edit, down from 4.20 ns. C took 1.39 ns.

- Generated `pbrs` string setters now reuse `Box<str>` and exact-capacity
  `Cow::Owned` buffers longer than 26 bytes. This saves one allocation.
  [Local measurements](docs/evidence/owned-string-inputs/README.md)
  show 39% less CPU for an 80-byte box and 5.8% more for a borrowed
  26-byte `Cow`. Oversized buffers still release their spare capacity.

- `pbrs-grpc` now creates a header map on the first write to new
  metadata. Cloning untouched metadata saves one 96-byte allocation
  on the [measured build](docs/evidence/grpc-empty-metadata/README.md).
  Copies of cached request headers share storage until a write.

- Generated `pbrs` messages check the wire size before reserving memory
  in `serialize()`, skip zero-byte writes and append directly to the owned
  output vector. In [48 local comparisons](docs/evidence/typed-serialize-20261216/empty/README.md),
  the first empty encode fell from 9.12 to 1.71 ns of CPU. Empty construction
  rose from 0.30 to 0.56 ns. A caller that immediately reads the returned
  bytes used 3.2% more CPU on the first encode of an 80-byte name.

- `pbrs-grpc` now preserves custom response metadata across repeated
  HTTP/2 replies and invalidates cached headers when the HPACK table
  changes. Never-indexed regular header values retain their sensitive flag.
- `pbrs-grpc` reuses small maps for exact minimal response headers and
  successful trailers with or without an empty `grpc-message`. In a
  [generated client test against grpc-go](docs/evidence/cl-09h/README.md),
  a single in-flight unary call used 3 allocation requests on plaintext
  and 6 on TLS, down from 10 and 13.

- Google-generated Rust bindings now pick the [packed integer
  conversion](docs/evidence/kernel-empty-bytes/README.md#packed-integers)
  once per field. Each empty repeated string or bytes value keeps its
  own slot and shares an immutable header. Parsing 1,024 empty values
  used 15 allocation requests, down from 1,048 in the local comparison.

- `pbrs` saves a buffer growth on the [first write of 9–16 short packed
  int64 values](docs/evidence/packed-first-write-20261216/README.md).
  Building and serializing 16 small IDs used five allocation requests,
  down from six. Existing output buffers keep their current growth policy.

- `scripts/conformance.sh --testee rust-out` now runs Google's generated
  Rust program and records a separate result. The selector previously
  ran the native program. [Compare coverage and known failures](docs/evidence/kernel-byte-runs/conformance.md).
- `pbrs` resolves a repeated string or bytes field once for consecutive
  one-byte tags in Google-generated messages. [Parsing 32 eight-byte
  values](docs/evidence/kernel-byte-runs/README.md) used 28–29% less CPU
  in two local comparisons with the previous Rust decoder. C upb still
  led. Length and UTF-8 checks apply to each value.
- `pbrs` batches packed fixed-width reads and writes for Google-generated
  messages and speeds up common packed boolean reads. The [kernel table](docs/benchmarks/README.md#google-wire-kernel)
  separates fresh parsing from writing a parsed message. Reading 256 fixed64
  values used [22% fewer instructions](docs/evidence/kernel-packed-decode/by-value/README.md)
  than the preceding Rust decoder in a local test.
- `pbrs-grpc` can [reuse standard request headers](docs/evidence/cl-09e/README.md)
  on repeated calls to the same method and origin. At eight concurrent
  unary calls, the client used about 1.4 fewer allocations per call
  in a local profile with a Tonic server.
- `pbrs-grpc` now emits a Channelz error and a tracing error when a backend
  returns `UNIMPLEMENTED` for Health Watch. The connection stays available
  and the [client stops checking it](pbrs-grpc/tests/lb_health.rs).
- `pbrs` reduces the cost of [building packed fields](docs/evidence/packed-setter-20261216/README.md)
  and [pushing the first value](docs/evidence/packed-push-20261216/README.md).
  Mutation skips rebuilding an empty encoding cache. Existing generated
  bindings pick up these changes with a runtime update.
- `pbrs` generated [child setters](docs/guides/codegen.md#replace-a-child-message)
  reuse storage on replacement. Update the runtime with the generator before
  regenerating checked-in code. Older generated code continues to work.
- `pbrs-grpc` [reserves space for a closed upload](docs/evidence/cl-09c/README.md)
  once, saving two allocations per RPC at 16 queued messages in local tests.

- [Compare the current benchmarks](docs/benchmarks/README.md) across Rust
  bindings, reflection, Google-generated messages and both gRPC endpoints.
  The [SX server reporter](bench/sx/README.md#score-all-six-servers) can
  score a fresh six-server grid with `--full`.
- `pbrs` now verifies [mixed UTF-8 policies](docs/evidence/kernel-utf8-20261207/field-policy/README.md)
  per field for Google-generated Rust messages. Invalid UTF-8 in a
  `VERIFY` field is rejected even beside an unchecked string. Mixed
  tables can now link validation metadata through `MiniField.sub`.
  Use `MiniTable::verifies_utf8` for the effective policy.
- `pbrs-grpc` now rejects [malformed health-check settings](docs/evidence/grpc-health-config/README.md)
  before replacing an active DNS policy. A null setting disables checking.
  A null service name inside an object selects server-wide checking.
- The [client deadline path](docs/evidence/cl-09b/README.md) saves one or
  two allocations per call in local tests. The [server handoff](docs/evidence/sv-09b/README.md)
  reduces the bidirectional poll frame from 11,016 to 4,088 bytes in
  the tested x86-64 build. End-to-end timing was inconclusive.

- Regenerate `pbrs` bindings to [skip temporary input views](docs/evidence/sx-child-windows/README.md)
  on directly stored eager children with singular scalar fields. On
  shared SX `Nested`, parsing and reading all fields took 9.46% less
  time at p50 in local paired rechecks. Existing bindings still work.
- Google's Rust bindings using the `pbrs` kernel now [write packed
  fixed-width fields and booleans](docs/evidence/kernel-packed/README.md)
  straight into the output. Encoding 256 packed `fixed32` values took
  two heap requests, down from ten.
- The `pbrs-grpc` client [sizes its upload buffer](docs/evidence/cl-09a/README.md)
  to the channel. At default depth the initial buffer in the generated
  Greeter client fell from 4,608 to 1,152 bytes. Concurrent refill during
  the fallback drain can require one extra growth.
- The `pbrs-grpc` server [saves one allocation per client-streaming
  or bidirectional RPC](docs/evidence/sv-09a/README.md). The handler
  passes the result directly to the writer. Stack use can increase
  during polling. The on-wire protocol and public APIs are unchanged.
- `pbrs` now [skips a large prefix](docs/evidence/sx-final-bytes/README.md)
  when the last `bytes` field would otherwise require a new copy of
  the full input slice. SX `Large` retained **98,376 fewer heap bytes**
  after parsing. Shared input and existing backing buffers keep the
  same behavior. Existing generated code gets the fix with a runtime update.
- Regenerated `pbrs` bindings can [validate long runs of repeated strings](docs/evidence/sx-strings-runs/README.md)
  in one pass. Invalid UTF-8 still stops the merge at the first bad
  field. Update the generator and runtime together before regenerating
  to use `LazyStr::merge_run`. Existing bindings keep their previous path.
- `pbrs` can decode [short UTF-8 strings](docs/evidence/sx-string-storage/README.md)
  near the end of a message without copying the input buffer. Parsing
  SX `Small` from a slice now takes zero heap allocations, down from one.
  `ProtoString::from_bytes` stores up to 26 bytes inline, up from 23.
- Writing [edited packed `uint32` fields](docs/evidence/sx-record-edit/README.md)
  now skips intermediate buffer growth when the first few values show
  the output needs more than eight bytes. The first write after editing
  all 1,000 records in SX `Large` used 1,014 allocation requests, down
  from 1,985.
- Forwarding a message with an unchanged [packed `uint32` field](docs/evidence/sx-record-forward/README.md)
  now reuses canonical bytes without allocating a value vector or
  a second payload. Out-of-range and overlong inputs still normalize.
- Existing `pbrs` bindings can [allocate short packed `uint32` fields once](docs/evidence/sx-count-read/README.md)
  on first read. This now includes complete five-to-eight-byte runs
  holding more than four values, alongside the earlier
  [9–15 byte cases](docs/evidence/sx-record-counts/README.md).
  No regeneration is needed.
- With unknown fields enabled, the dynamic JSON reader now validates
  ignored values at the message root without building their arrays or
  objects. Duplicate names, malformed escapes and excessive nesting still
  fail the read.
- Dynamic JSON reads now decode ordinary messages one field at a time,
  skipping the top-level JSON object allocation. Unknown fields still
  undergo duplicate-key checks, including inside nested values.
- Dynamic JSON reads now track the first field number without allocating
  a set. A second spelling of the same field still fails, even when the
  first value was null or an empty list.
- JSON parsing now checks for duplicate keys and inserts each new key in
  one map lookup. Escaped duplicates and duplicates inside ignored values
  still fail the read.
- `MessageDescriptor::field_by_name` [avoids two temporary strings](docs/evidence/reflection-name-misses/README.md)
  when a lowercase field name is missing. Mixed-case lookups lowercase
  the name at most once. Name, JSON and extension lookup order is unchanged.
- [Reflected reads](docs/evidence/reflection-shared-cache/README.md) now
  borrow the root parse table. The first two message types skip the map
  lookup once warm. Other types initialize independently. Descriptor pools
  reserve a small slot per registered type, including types never read.
- `DynamicMessage::parse_with_pool` [avoids two temporary references](docs/evidence/reflection-short-read/README.md)
  on fresh reads. The parser skips a second walk over scalar values when
  an initially empty message has no required fields and resolves no
  nested types. Merges still validate existing children.
- `DynamicMessage` can [skip parse-table setup on empty input](docs/evidence/reflection-empty-read/README.md)
  for small pooled schemas and standalone descriptors. Required fields
  and existing partial children still undergo validation. Reads of the
  [first table cached in a pool](docs/evidence/reflection-empty-read/README.md#what-does-a-registered-descriptor-cost)
  skip the read lock and hash lookup. Other types keep using the shared map.
- `DynamicMessage` [reads repeated numbers](docs/evidence/reflection-packed-growth/README.md)
  with a shared scalar decoder. It [looks up the list once](docs/evidence/reflection-packed-insert/README.md)
  per packed run and skips intermediate allocations for fixed-width values.
  Closed enums still preserve unknown numbers. Update `pbrs` to use these
  improvements with existing descriptors.

- `pbrs-grpc` now [backs off keepalive PINGs](docs/guides/transport-controls.md#when-the-server-reports-too-many-pings)
  on new connections after a server reports `too_many_pings`.
- An [open response stream](docs/guides/transport-controls.md#can-an-open-stream-finish-when-another-call-retries)
  can now finish when another RPC retries after GOAWAY or `REFUSED_STREAM`.
  This fixes premature disconnects on direct, resolver and balanced channels.

- `DynamicMessage::serialized_len()` now checks packed fixed-width values
  in groups of eight. It still skips mismatched values and counts valid
  ones after them. Update `pbrs` to use this with existing descriptors.

- When a reflected message has just one known field and it is packed,
  `pbrs` now reuses the payload length while
  [writing to a caller's buffer](docs/evidence/reflection-preflight/README.md).
  `DynamicMessage::encode` still checks the total size, including unknown
  fields, before writing. Updating the runtime is sufficient.

- Generated `pbrs` parsers now avoid reserving room for hundreds of
  children when one to four repeated messages precede a large field.
  Regenerate your Rust bindings to get the change. The bundled
  `ListValue` already includes it. [Five or more consecutive children](docs/benchmarks.md#parse-a-short-list-of-messages-next-to-a-large-field)
  can still reserve space based on the rest of the input.

- `pbrs` now decodes one-byte `bytes` values from shared input without
  allocating for each value or keeping the input alive. This applies to
  default singular, repeated and map values with `parse_bytes`. Existing
  generated bindings only need a runtime update.

- Generated `pbrs` parsers now count consecutive strings or bytes values
  before reserving storage. A large field after the run no longer inflates
  that reservation. Regenerate your Rust bindings with the updated generator
  to pick up this change. The bundled `FieldMask` already includes it.

- `pbrs` can [forward unread packed `int32` IDs](docs/evidence/packed-borrow-int32-20261214/README.md)
  without decoding the values when a single retained byte range
  is canonical and at most 32 bytes. The first write caches just
  the payload for private input. With a shared slice it can copy
  directly into the output. This also covers packed open enums.
  Existing generated bindings only need a runtime update.
  The [output buffer guide](docs/benchmarks.md#reuse-the-output-vector)
  shows how to reuse capacity when the consumer has finished reading.

- `pbrs` now [sizes the packed `int32` buffer through the first wider ID](docs/evidence/packed-mixed-write-20261214/README.md)
  after at least eight one-byte IDs. For IDs 1 through 8 followed by
  `128` or `-1`, encoding decoded values saves one allocation.

- `pbrs` now [decodes short packed `int32` runs in one allocation](docs/evidence/packed-short-read-20261214/README.md)
  when 8 to 15 values each fit in one byte. For nine IDs, the first
  read saves two reallocations. This also works for [mixed widths](docs/evidence/packed-mixed-read-20261214/README.md)
  in a 10–15 byte payload that starts with eight one-byte IDs.
  Updating the runtime is enough.

- `pbrs` now [reserves space when reading packed varints](docs/evidence/packed-decode-capacity-20261214/README.md)
  that start with nine ten-byte values in a 90–160 byte payload.
  This saves two reallocations on the first read of
  16 negative `int32` IDs. Existing bindings benefit from a runtime update.

- `pbrs` now [encodes small packed `int32` values together](docs/benchmarks.md#forward-a-packed-field).
  For 16 decoded one-byte IDs this saves one allocation on the first write.
  For [16 negative IDs](docs/evidence/packed-negative-int32-20261214/README.md),
  the writer now reserves the payload once, saving four reallocations.
  Existing generated bindings benefit from a runtime update.

- When a packed varint field [releases a large shared input](docs/benchmarks.md#when-does-a-packed-field-keep-the-input),
  `pbrs` now keeps one or two payload bytes in the field itself. This
  saves one allocation on that path. The parser also [skips creating a
  temporary window](docs/evidence/packed-byte-sibling-20261214/README.md)
  when the field must detach. Updating the runtime is enough for
  generated parsers that use `append_varint_run`. The [byte storage
  guide](docs/guides/bytes.md#should-i-select-this-field) shows when
  another field can keep the same input alive.

- When a [short packed ID run precedes a large batch](docs/benchmarks.md#parse-a-small-id-before-a-large-batch),
  `pbrs` can now keep one or two payload bytes in the field without
  copying the entire borrowed input. An empty run can also skip the
  copy. Existing generated parsers that call `append_varint_run` benefit
  with a runtime update.

- Regenerated `pbrs` parsers now skip allocating field storage for
  [empty packed runs](docs/benchmarks.md#parse-a-field-sent-in-several-runs).
  Merging an empty run preserves earlier values and still checks the length.

- Regenerated `pbrs` bindings now [skip allocating storage](docs/benchmarks.md#replace-or-refill-a-packed-field)
  when you assign an empty batch to an absent packed field. The setter
  still clears existing values.

- `pbrs` now [clones messages with packed fields](docs/benchmarks.md#clone-a-message-with-packed-fields)
  more efficiently. Empty fields skip the allocation helper and decoded
  fields initialize their new cache directly. Unread runs stay lazy.
  Existing generated bindings benefit when you update the runtime.
  The guide shows how to [release shared input before caching a copy](docs/benchmarks.md#keep-the-values-without-keeping-the-input).

- `pbrs` now reuses the field allocation when
  [appending packed wire payloads](docs/benchmarks.md#append-a-packed-payload).
  Repeated calls to `Packed::append_wire` can reuse the decoded values
  buffer too. Existing generated code that calls this method benefits
  from a runtime update alone.

- `pbrs-grpc` now records a qualifying server refusal without yielding
  during the retry budget update. Dropping a unary or server-streaming
  call just after its trailer was logged could previously allow an extra
  retry on another method.

- `pbrs-grpc` now returns a successful unary reply and restores its retry
  credit in the same poll after response hooks accept it. Previously,
  dropping a call that yielded at this point could suppress a retry on the
  next call. A rejected reply still earns no credit.

- `DynamicMessage::serialize()` now writes an immediate child with one
  scalar or one packed field directly into the returned vector. This
  avoids a temporary vector and a second copy for wrappers around large
  strings, bytes or packed numbers. Empty children stay present. Groups,
  children with unknown fields and deeper nesting keep their existing
  encoding.

- `pbrs` now reuses the length of one immediate child when
  `DynamicMessage::encode` writes to a caller-provided buffer. This
  avoids a temporary vector for the last known singular message with a
  length prefix. Other children can still allocate. `serialize()` keeps
  its single pass.

- `pbrs` now reports the exact `DynamicMessage::serialized_len()` for
  MessageSet items and maps with incomplete or delimited entry descriptors.
  Callers can use that length to allocate an output buffer. The encoded
  bytes are unchanged.

- `pbrs` now [respects field presence](docs/guides/performance.md#what-happens-with-runtime-descriptors)
  when merging a `DynamicMessage`. An implicit zero or empty string in
  the source leaves the current value intact, including in nested
  messages. Optional fields and values present in the original bytes
  can still reset a field.

- `pbrs` skips redundant continuation checks when
  [decoding integers that use three or more bytes](docs/evidence/varint-merge-20261213/README.md).
  Truncated and overflowing values still stop at the same byte.

- Regenerated `pbrs` bindings now [merge implicit scalars](docs/guides/migration.md#how-do-i-merge-two-messages)
  without a temporary byte buffer for messages such as `Timestamp` and
  `Duration`. Sources with unknown fields keep the existing wire merge.

- The `pbrs-grpc` [bidirectional streaming guide](docs/service-config.md#what-if-my-upload-fails-during-a-reply)
  explains which read returns `CANCELLED` after an upload failure and
  when to drop the response to release a channel slot.

- `pbrs` now copies a small packed payload when keeping it would hold
  a disproportionately large shared `Bytes` input alive. This costs one
  extra allocation for that payload. Other fields can still retain the input.

- `pbrs-grpc` now returns `Ok(None)` on a delayed first read when a
  server-streaming or bidirectional response [ended in the initial headers](docs/service-config.md#can-i-read-trailers-after-the-deadline)
  with OK before the deadline. Read custom fields on `Response::metadata()`.
  Unfinished responses still time out.

- `pbrs-grpc` keeps [response trailers](docs/service-config.md#can-i-read-trailers-after-the-deadline)
  available after a server-streaming or bidirectional call ends successfully.
  In `0.1.3`, calling `trailers()` after the deadline could return
  `DEADLINE_EXCEEDED` despite an earlier clean end.

- `pbrs-grpc` now honors [cancellation during response decoding](docs/service-config.md#what-if-i-cancel-during-response-decoding).
  Unary and client-streaming calls return local `CANCELLED` even if a custom
  decoder returns a valid reply or forwards an error from another RPC.
  The cancelled call leaves the shared retry budget unchanged.

- `pbrs-grpc` now returns local `CANCELLED` if `CallHandle::cancel()`
  returns while the binary logger handles a valid [response message](docs/service-config.md#what-if-i-cancel-while-the-client-logs-a-response-message),
  even if a unary or client-streaming reply already has a queued OK trailer.
  The cancelled call leaves the shared retry budget unchanged. A qualifying
  peer error after unary response headers costs one token, even with logging
  disabled. The client never replays that committed call.

- `pbrs` now writes packed fields in `DynamicMessage` directly into
  the output buffer and selects each scalar encoder outside the loop
  over values. When eight consecutive fixed-width values match the
  field type, the writer can send 32 or 64 bytes to your buffer in
  one call. Custom sinks should accept a write across segment boundaries.
  For fixed-width fields, [choose the matching `Value`](docs/guides/codegen.md#which-value-should-i-push).
  `serialized_len` also agrees with the writer when
  `push` receives a value of the wrong type for a packed fixed-width field.
  See [how to append a repeated extension](docs/guides/codegen.md#read-and-append-a-repeated-extension).

- `pbrs` now generates [typed Edition 2024 extensions](docs/guides/codegen.md#read-and-write-typed-extensions)
  for all ten singular integer types, `bool`, `float` and `double`.
  The generated constants handle ZigZag (`sint32`, `sint64`) and fixed-width
  (`fixed32`, `fixed64`, `sfixed32`, `sfixed64`) encoding automatically.
  Floating-point reads and writes preserve signed zero
  and NaN payloads. Use the matching generator and runtime and select each
  extension by name. The extension and its message must share a file.

- `pbrs-grpc` now counts a qualifying peer failure once toward the
  [shared retry budget](docs/service-config.md#does-a-slow-logger-change-the-retry-budget)
  even when binary logging runs past the deadline or you
  [cancel during trailer logging](docs/service-config.md#what-if-i-cancel-while-the-client-logs-a-trailer).
  This prevents an extra retry on the next call for all four native
  RPC shapes. A returned local cancellation still costs no token.

- `pbrs-grpc` now preserves a peer's `CANCELLED` or `UNAVAILABLE`
  trailer when a binary log callback crosses the deadline during a
  server-streaming or bidi read. The caller keeps the message, binary
  details and metadata. See [stream deadlines and logging](docs/service-config.md#can-logging-change-a-peer-error-into-a-timeout).

- `pbrs` now validates long runs of mixed-width packed integers in
  overlapping windows. Regenerate bindings with the matching runtime
  to reduce allocations when a field arrives in multiple runs. See
  [how to read packed integers](docs/benchmarks.md#read-packed-integers-from-a-complete-message).

- Regenerated `pbrs` bindings on little-endian targets now size and write
  packed fixed-width fields without caching a second copy of the values.
  This also works after edits. See [how to reuse an output buffer](docs/benchmarks.md#forward-a-packed-field).

- Generated `pbrs` parsers allocate less when a sender splits a packed
  fixed-width field across several runs. Regenerate bindings with the
  matching runtime to pick up the change. The [packed field guide](docs/benchmarks.md#parse-a-field-sent-in-several-runs)
  explains which messages benefit and how to check your workload.

- `pbrs` avoids copying nested definitions while loading a descriptor set
  and uses fewer allocations for source locations. The
  [source location example](docs/guides/codegen.md#find-the-source-of-a-field)
  shows how to find a field's declaration and comments without generated code.

- `pbrs` speeds up repeated `DescriptorPool::from_file_descriptor_set`
  lookups and avoids scanning the input twice to select a cache slot.
  The [reflection guide](docs/guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors)
  shows how to keep one pool across messages. The table API docs now
  link to `build_table` only when `reflect` is enabled.

- `pbrs` now calls `PackedCodec::validate` once per `Packed::append_bytes`
  call. Merging more runs [reuses the field’s storage](tests/repeated_storage.rs)
  and reads the incoming slice directly. A validation error leaves the
  original values intact.

- `pbrs-grpc` now logs [one request and the selected response](docs/service-config.md#which-server-answered-a-hedged-call)
  on a hedged unary call. Even when two servers receive the request,
  the client records one header, message and half-close. Only the selected
  response supplies the peer address and trailer.

- `pbrs-grpc` [client binary logs](docs/service-config.md#what-does-a-retry-look-like-in-the-log)
  now record one request across sequential retries, including messages
  written to a live upload after a retry. A discarded trailers-only rejection
  no longer adds an extra `ServerTrailer` or takes the final server's
  peer address. Use lifecycle observers to count attempts.

- `pbrs-grpc` preserves a received `CANCELLED` or `UNAVAILABLE` status
  and its metadata if the deadline passes [during binary logging](docs/service-config.md#can-logging-change-a-peer-error-into-a-timeout).
  This fixes false local timeouts on direct unary and streaming calls.
  On client-streaming and bidirectional calls with retries enabled,
  observers now report the peer error without a false cancellation.
  An expired deadline still prevents another attempt.

- `pbrs-grpc` now [logs the peer trailer](docs/service-config.md#why-did-a-reset-upload-log-a-server-trailer)
  when a server rejects a closed client-streaming or bidirectional upload
  with `CANCELLED` or `DEADLINE_EXCEEDED` and resets the HTTP/2 stream.
  The returned status and metadata are unchanged.

- `pbrs-grpc` [client binary logs](docs/service-config.md#who-cancelled-the-server-stream)
  now record one `Cancel` when you cancel a blocked server-streaming
  upload. A trailers-only `CANCELLED` reply from the server records a
  `ServerTrailer` without a local `Cancel`.

- `pbrs-grpc` no longer reports a server's `DEADLINE_EXCEEDED` or a
  prompt sender error with that code as a client cancellation on
  direct client-streaming and bidirectional uploads. The
  [lifecycle observer](docs/service-config.md#did-the-upload-time-out-on-this-client)
  still reports local expiry. Returned statuses and retry rules are unchanged.

- The [Prost migration guide](docs/guides/migration.md#serialized-byte-order)
  corrects the field-order guidance for `oneof`. Prost and `pbrs` can
  serialize the same values in different orders. The wire format is unchanged.

- `pbrs-grpc` now counts a qualifying server rejection against the shared
  [retry budget](docs/service-config.md#8-throttling) even when a unary or
  server-streaming request is too large to replay. The client sends the
  request once. Later calls on that channel can stop retrying sooner.

- `pbrs-grpc` now preserves a server's `DEADLINE_EXCEEDED` on unary and
  server-streaming calls with [timeout-only retries](docs/service-config.md#62-deadline-budget-rt-03).
  Listing that code still allows a retry. The client no longer counts these
  peer responses as local attempt timeouts or reports a spurious cancellation
  to the lifecycle observer before commitment.

- `pbrs` now calculates a varint's encoded length from its significant bits.
  This speeds up `serialized_len()` after edits to wide integer fields,
  including negative `int64` values. Wire bytes and public APIs are unchanged.

- `pbrs` now uses fixed-size writes for three- to seven-byte varints.
  This reduces the cost of [editing and serializing packed integers](docs/guides/codegen.md#edit-a-repeated-number-in-place)
  and encoding into a reused vector. Existing schemas and wire bytes stay the same.

- `pbrs` now encodes eight- to ten-byte varints directly. This reduces the work of
  serializing [negative `int32` and `int64` values](docs/guides/codegen.md#choose-a-type-for-negative-numbers),
  especially in packed fields. Existing schemas and wire bytes stay the same.

- When you [edit a packed `int64` field](docs/guides/codegen.md#edit-a-repeated-number-in-place),
  `pbrs` now estimates the space needed for serialization from the first few
  values. Longer fields need fewer buffer allocations. The wire format is unchanged.

- Reduced the work needed for [repeated edits to packed numbers](docs/guides/codegen.md#edit-a-repeated-number-in-place).
  The runtime keeps the decoded vector ready between edits and still
  invalidates the encoded bytes on each write.

- Building the `pbrs` conformance test program with a partial Google
  protobuf checkout now uses the complete bundled descriptors. Missing
  Editions files previously caused JSON conversion failures even when
  `protoc` reported success.

- You can now [copy a repeated `bytes` field](docs/guides/codegen.md#copy-a-repeated-field)
  between generated messages with `copy_from`. The destination owns the
  copied bytes. Vector-backed fields now reuse available capacity and
  grow at most once for a batch of values. Numeric and boolean batches now
  copy directly from the source slice, preserving the exact bits of
  floating-point values.

- Fixed a panic in overflow-checked builds of `pbrs-grpc` when the native
  HTTP/2 encoder reused a header name during eviction just as its HPACK
  insertion counter wrapped. The replacement now uses the same wrapping
  arithmetic as insertion.

- The [server-streaming greeter](docs/guides/rpc-shapes.md#reading-a-stream)
  now queues three ready replies without a producer task. Its `ServerHello`
  example rejects names over 128 UTF-8 bytes with `ResourceExhausted`,
  matching the production example. The library's limits are unchanged.

- `pbrs-grpc` can now retry [client uploads](docs/service-config.md#retrying-a-small-client-upload)
  and [bidirectional requests](docs/service-config.md#when-a-bidirectional-call-fails)
  under a configured method policy while the sender is still open.
  After a retryable trailers-only error, keep using the original sender.
  The client sends saved messages before new input. Ordinary response
  headers or replay overflow prevent another attempt. **Enable retries
  only for operations safe to repeat.**

- `pbrs` now [appends batches of repeated values](docs/guides/codegen.md#append-repeated-values)
  using the backing vector’s bulk operations and reduces setup work for
  the first write to a packed field. Existing generated code can use the
  change without regeneration.

- `pbrs` now supports [`contains_key`](docs/upb.md#checking-whether-a-map-has-a-key)
  on `MapView` and `MapMut`. A key with a default value counts as present.

- `pbrs` can now [edit repeated messages in place](docs/upb.md#editing-repeated-messages)
  with Google's generated Rust API. Use `iter_mut()` on the field proxy
  and step from either end with `next()` or `next_back()`.

- `pbrs` now accepts [complete field tags up to five bytes](docs/evidence/bounded-tags-20261212/README.md)
  even when the tag uses redundant bytes. Previously these inputs failed
  before the message reached the application. This also affects typed
  extensions and unknown fields. Newly written tags use the shortest
  encoding. Forwarding an unchanged lazy child can preserve its original
  bytes. Truncated tags, overflow and field zero still fail.

- `pbrs` now [reports custom codec errors](docs/evidence/packed-segments-20261212/README.md#a-merge-could-hide-a-decode-error)
  when appending a second packed run requires decoding the first. Previously,
  the merge could succeed with partial values. Validation errors preserve the
  field. A decode error during the merge leaves it empty.

- `pbrs` speeds up [validation](docs/evidence/packed-construction-20261211/README.md) and decoding of packed integers
  with mixed widths and negative `int32` and `int64` values. The wire format
  and generated API are unchanged. Local measurements on one Linux host
  showed these improvements in generated consumers.
  - Parsing and reading 256 negative IDs used [four allocation calls instead of nine](docs/evidence/packed-decode-20261211/README.md).
  - Parsing and reading 256 nine-byte IDs was [1.38× faster than `3680a6b`](docs/evidence/packed-boundaries-20261211/README.md).
  - The decoder can now read two integers from one 16-byte window. Parsing and
    reading 256 mixed five- to nine-byte IDs used [about 20% less CPU time than `b380fa6`](docs/evidence/packed-pairs-20261211/README.md).

- `pbrs-grpc` adds [DNS startup recovery](docs/resolver-contract.md#recovering-from-an-invalid-first-dns-config).
  With `ResolverConfig::with_dns_service_config_recovery(None)`, wait-for-ready
  calls can resume on the same channel after an invalid first configuration.
  Pass `Some(json)` for a validated fallback. Existing callers still get
  `InvalidArgument` at startup.

- `pbrs-grpc` now routes new calls according to DNS load-balancing changes
  on an existing channel. Previously, the channel could report `round_robin`
  while still sending every call to one backend. Open streams keep their
  original connection during the drain period. Invalid refreshes preserve
  the working picker, and method-only edits preserve rotation order.
  [Updating a live channel](docs/resolver-contract.md#dns-service-config-choices)

- A DNS channel now rejects a selected `pick_first` whose configuration is a
  string, number, boolean, or array. Previously such a refresh could silently
  remove an active request-size limit. Both `{}` and `null` select default
  settings. [DNS resolver behavior](docs/resolver-contract.md#dns-service-config-choices)

- Seven workspace dependency patch updates clear 13 RustSec advisories from
  the root lockfile. [Affected versions and checks](docs/security.md#workspace-dependency-audit-december-11-2026)

<a id="post-candidate"></a>
<a id="release-0-2-4"></a>

## 0.2.4 / 0.1.3 (2026-12-10)

Published `pbrs 0.2.4`, `pbrs-grpc 0.1.3` and `protobuf-tonic 0.1.3`
from [`v0.2.4`](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.4)
at `065dea4`. Both adapters require `pbrs 0.2.4` for runtime and build-time
code generation. [Registry checksums](docs/release-readiness.md#published-versions)

### Included in the local rehearsal at 065dea4

- The release lockfile selects Serde, serde_core and serde_derive 1.0.230.
  Previously a fresh offline application seeded from the lockfile could fail
  before making its first RPC because the only cached versions had been yanked.

- `pbrs::ProtoStr::to_cow_lossy()` gives Google-generated string getters
  the upstream borrowing API. Valid UTF-8 borrows the field bytes. Malformed
  sequences produce owned replacement text and preserve the original field.
  [Generated getter and official peer comparison](docs/upb.md#reading-a-generated-string-as-utf-8)

- `pbrs-grpc` DNS channels now accept a usable load-balancing policy even
  when a later alternative contains an invalid option. This applies at startup
  and on live configuration refresh. An invalid option in the selected policy
  still rejects the document and preserves the previous method settings.
  [DNS policy validation](docs/resolver-contract.md#dns-service-config-choices)

- `pbrs-grpc` keeps the last working method config when a DNS refresh lists
  only unregistered load-balancing policies. Previously this could silently
  remove a request-size limit. New backend addresses still take effect.
  [Native and grpc-go regression cases](docs/evidence/grpc-a2-dns-20261208/README.md#dns-load-balancing-policy-validation)

### Included in the local rehearsal at fcc4d0a

- Native `pbrs-grpc` clients now select the first matching A2
  `grpc_config` DNS TXT choice. Rust language, OS hostname and percentage
  selectors work with either an ordered `loadBalancingConfig` or the older
  `loadBalancingPolicy` name. Two-backend tests cover actual routing and
  method-policy refresh. [DNS configuration and compatibility](docs/resolver-contract.md#dns-service-config-choices)

### Included in the local rehearsal at 6cccf5a

- The experimental kernel for Google-generated bindings now preserves the
  destination message type when copying an absent child or default view.
  Previously a subsequent setter could return the new field value while
  serialization emitted an empty message. `copy_from`, `to_owned`, and
  nested, repeated and map writes have generated-consumer regression tests.
  [Copying default views](docs/upb.md#copying-an-absent-child)

- With the optional `otel` feature, native gRPC servers now preserve vendor
  state split across multiple W3C `tracestate` fields, in wire order.
  Valid tenant punctuation and printable `~` values survive propagation.
  A duplicate vendor key among the first 32 supported members discards
  the vendor list and preserves the parent trace. Native clients also
  omit duplicate or oversized application-supplied lists. For 32 valid
  members, direct context injection now requests 35 allocations, down
  from 103 in the matched consumer.
  [Using trace propagation and its SDK limit](docs/guides/operations.md#propagate-w3c-trace-context)

### Included in the local rehearsal at dc94741

- The pure-Rust kernel for Google-generated bindings now reuses descriptor
  lookups while decoding a message with consecutively numbered fields. On
  one host, parsing eight occurrences of field 64 in a 68-field schema
  fell from 502 ns to 283 ns. Google upb used 126 ns and C++ used 139 ns
  on the same input. Allocation counts were unchanged.
  [Kernel comparisons, sparse controls and official conformance](docs/evidence/kernel-upb-lifecycle-20261207/dense-prefix/README.md)

- Mapping a native server request now defers building TCP connection
  extensions until a handler reads them or takes the request parts.
  Generated Prost-compatible handlers that only consume the message avoid
  three allocation requests per mapped TCP request in the measured unary case.
  [Matched native/Tonic attribution and native before-and-after TCP runs](docs/evidence/grpc-unary-envelope-allocations-20261207/README.md)

- Native gRPC clients now reject a packed `google.rpc.Status` whose code
  conflicts with the outer `grpc-status` when reading typed error details.
  `Status::rpc()` and `Status::error_details()` return `INTERNAL`. The
  original code, message and raw bytes remain available to callers. A
  server constructing a typed status with an unrecognized numeric code
  receives `INVALID_ARGUMENT`. An empty details trailer on an error is
  distinguished from an absent trailer. Native servers omit status details on
  successful responses. [Handling rich errors](docs/guides/operations.md#rich-errors-with-errordetails)

### Since the local rehearsal at 72962a5

- Generated default map setters now accept a typed vector of key/value pairs
  through `pbrs::Map::from(entries)` or `entries.into()`. A nonempty map
  reuses the vector allocation and preserves duplicate entries in wire order.
  [Generated setter example](docs/guides/maps.md#build-a-default-map-from-owned-entries)

- A native gRPC binary log header limit now covers all metadata pairs in each
  request header, response header or trailer. The logger counts the key and
  emitted value, skips pairs that do not fit, and records later pairs that do.
  For example, `*{h:4}` can include `x=123`. Earlier versions truncated
  each value separately. Received `grpc-trace-bin` is exempt.
  Binary log encoding writes metadata directly into its enclosing protobuf
  message. In a four-pair request-header benchmark this reduced heap requests
  from 22 to eight. [Wire and allocation comparisons](docs/evidence/grpc-a16-metadata-encode-20261207/README.md) ·
  [Binary log capture limits](docs/grpc.md#binary-logging)

- Native gRPC clients now record the connected TCP peer once in binary
  logs, including balanced endpoints and plaintext or TLS CONNECT tunnels.
  A trailers-only reply records the peer on the trailer.
  [Binary logging](docs/grpc.md#binary-logging)

### Included in the local rehearsal at 72962a5

- Generated string-key maps accept owned Rust `String` keys in both the
  default and ordered layouts. Inserting a long owned string can transfer its
  buffer into the field. [Map insertion example](docs/guides/maps.md)
- Native gRPC binary logs now include received `grpc-trace-bin` values in
  full, even with a zero-byte header limit. Repeated trace values keep
  their wire order. Application metadata continues to omit reserved headers.
  [Binary log capture and limits](docs/grpc.md#binary-logging)

- A native gRPC client can now retry solely when an attempt takes too long.
  Set `retryableStatusCodes` to `[]` and supply `perAttemptRecvTimeout`.
  A prompt `UNAVAILABLE` is returned after one attempt.
  [Retry policy fields](docs/service-config.md#4-retry-policy-fields-and-validation)
- Native gRPC binary logs now record one entry per message when a client
  or server sends shared bytes. A message split across several buffers
  keeps its original length and applies the capture limit once. Previously
  a two-message upload could produce three client message entries.
  [Binary logging and coverage](docs/grpc.md#binary-logging)
- The Google-generated Rust wire kernel now borrows each resolved field
  descriptor during parsing. On one AMD host, parsing and dropping a
  six-scalar message improved by 1.06–1.07× in paired runs. Parsing all
  six fields still requested four allocations totaling 310 bytes.
  [Kernel performance and Google controls](docs/scoreboard.md#product-goals)
- Native gRPC service configs now accept integer status codes and
  case-insensitive names in retry and hedging policies. For example,
  `[14]` and `["unavailable"]` both retry an eligible `UNAVAILABLE` call.
  Unknown codes produce a configuration error with the offending array index.
  [Service-config status codes](docs/service-config.md)
- Replacing a message registered in a reflection `DescriptorPool` now
  releases the retired descriptor's compiled parse table. Applications
  that reload schemas can keep a previous pool for readers using the old
  schema. The reflection guide shows how to reuse a table across a batch.
  [Read and edit messages with runtime descriptors](docs/guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors)
- Native client-streaming and bidirectional RPCs now settle the channel's
  retry budget. A completed upload or bidirectional response can restore
  retries during recovery. A qualifying server failure can suppress the
  next retry during an outage. An error forwarded from a different RPC
  keeps its original details and leaves the upload target's budget alone.
  A native server forwarding a wire-backed response stream also settles
  the upstream client's budget on completion.
  [Request-stream retry behavior](docs/retry-contract.md#streaming-request-accounting)
- The kernel for Google's generated Rust bindings reuses a field descriptor
  the decoder has already looked up. Parsing and reading six scalars used
  less CPU in 15 of 16 paired blocks on one AMD host. Parsing field 4095
  took 89.93 ns against 92.63 ns before the change. The six-scalar parse
  still requested four allocations totaling 310 bytes.
  [Google comparisons, oneof and sparse controls](docs/evidence/kernel-upb-lifecycle-20261207/resolved-fields/README.md)
- The native gRPC client now accounts exactly for retry credits in
  thousandths of a token. With four tokens and a `0.1` refund, ten successful
  calls could previously leave just enough rounding error to send an extra
  retry during an outage. The client now stops at the same boundary as
  grpc-java and grpcio. [Boundary cases and finer ratios](docs/evidence/grpc-a6-throttle-precision-20261207/README.md)
- The kernel for Google's generated Rust bindings now reads and writes
  sparse field numbers correctly when a field-number skip starts with
  MiniDescriptor digit 31. In a schema with fields 1, 64 and 4095, older
  builds could write field 64 as field 2 or return the default for a
  present field 4095. All 51 fixed cases matched Google Rust and C upb.
  [Affected schemas and wire examples](docs/upb.md#sparse-field-numbers-in-googles-generated-rust-bindings)
- A native gRPC client now charges each failed unary hedge that qualifies
  for throttling. With four starting tokens, consecutive calls to an
  unavailable backend sent two attempts and then one, down from four on
  each call. A previously dispatched attempt can still succeed.
  [Attempt counts against grpcio and grpc-java](docs/evidence/grpc-a6-hedge-throttle-20261207/README.md)
- A native gRPC client's retry budget survives DNS service-config changes.
  Doubling the capacity doubles the remaining balance. A call already in
  flight uses the new refund rate and the failure codes selected at its
  start. A resolver refresh during an outage therefore preserves throttling.
  [Retry throttling on resolver updates](docs/service-config.md#8-throttling)
- A pending or abandoned server stream no longer refunds the native gRPC
  client's retry budget. A completed OK stream refunds once. A qualifying
  failure in final trailers charges the budget for future calls, even after
  the caller received a message. [Wire cases and official peer results](docs/evidence/grpc-a6-stream-throttle-20261207/README.md)
- Strict parsing of message-valued maps in Google's generated Rust bindings
  now reports an incomplete required field even when a later fragment or
  entry supplies it. Partial parsing still exposes the completed value.
  [Map lookups and error behavior against Google](docs/evidence/kernel-map-message-defaults-20261207/README.md#required-field-checks-during-map-decoding)
- Cloning a Google-generated Rust message now copies only the current
  string and byte values and reuses the destination's field storage.
  For a 1 KiB field assigned eight times, the clone needed 7 heap requests
  for 1,305 bytes, down from 26 for 9,866 bytes. [Clone CPU and allocation costs](docs/evidence/kernel-clone-20261207/README.md)
- The runtime for Google's generated Rust bindings now reports an encode
  error when a message or group exceeds Google's 99-child encoding depth.
  Appending preserves the caller's output buffer on that error. `MergeFrom`
  now surfaces a failed wire merge, while `Clone` and `CopyFrom` preserve
  the in-memory tree. [Depth limits and peer results](docs/upb.md#serialization-depth-in-googles-generated-rust-bindings)
- Sequential native gRPC retries now charge the A6 throttling bucket for
  each qualifying failed attempt, including the last one allowed. This
  bounds retries during an outage and keeps ordinary application errors
  from suppressing a later retry. [Attempt counts against an official server](docs/evidence/grpc-a6-throttle-20261207/README.md)
- Native gRPC clients send `grpc-previous-rpc-attempts` on configured
  retries and subsequent hedges. Native server handlers can read the count
  with `request.metadata().previous_rpc_attempts()`. A transparent
  transport replay retains the current policy attempt number.
  [Retry metadata](docs/retry-contract.md#previous-rpc-attempts)
- Google's generated Rust map accessors now return the typed default for
  a key whose scalar or enum value was omitted on the wire. Unknown fields
  in a scalar-valued entry are forwarded without replacing an existing key.
  [Wire cases against Google Rust and C/upb](docs/upb.md#map-defaults-in-googles-generated-rust-bindings)
- A message-valued map entry with an omitted value now owns a default
  child. Generated accessors can read its proto2 defaults, and each key's
  child can be modified independently. Unknown entry fields are forwarded
  as parent unknown data. [Message-map compatibility and depth limits](docs/evidence/kernel-map-message-defaults-20261207/README.md)
- The gRPC service-config parser rejects `retryThrottling.maxTokens` above
  the A6 ceiling of 1000. This also prevents a configuration so large that
  a one-token debit rounds back to the original balance.
  [Service-config bounds](docs/service-config.md#8-throttling)
- The native gRPC client restarts exponential backoff after a server asks it
  to retry immediately or after a delay. This fixes unary and server-streaming
  calls that could miss their deadline on a later retry. The configured
  attempt limit still applies. [Retry contract](docs/retry-contract.md#1b-shipped-policy-engine-unary)
- Google's generated Rust bindings now reject invalid UTF-8 in repeated
  strings and map keys and values when their linked MiniTable requires
  verification. Fields configured with `NONE` and fields declared `bytes`
  remain permissive. Two mixed-policy cases are still open.
  [Supported configurations and peer results](docs/upb.md#utf-8-validation-in-googles-generated-rust-bindings)
- The experimental Google Rust bindings kernel now links arena-owned message
  allocations directly. A six-scalar decode needed four heap requests for
  310 bytes, down from five for 342 bytes. Joining two arenas transfers their
  message nodes in constant time. Arrays, maps and byte buffers still have
  their own transfer costs. [CPU and allocation measurements](docs/evidence/kernel-upb-lifecycle-20261207/first-message/README.md) · [Lifetime tests](docs/unsafe-invariants.md#pointer-provenance-invariant)
- The experimental kernel that runs Google's unmodified Rust bindings now
  preserves destination values when merging an object with implicit proto3
  defaults. An explicit zero on the wire still overwrites the destination.
  Optional fields, oneofs and signed floating-point zero keep their presence.
  This fix follows the candidate at `9b3b337`. [Generated consumer and peer checks](docs/upb.md#field-presence-with-googles-generated-rust-bindings)
- The experimental Google Rust bindings kernel now applies the declared packing
  format when serializing repeated scalars, including the proto2 expanded
  default and per-field overrides. [Wire compatibility checks](docs/upb.md#packed-repeated-scalars-in-googles-generated-rust-bindings)

### Included in the December 7 rehearsal at 9b3b337

- Generated messages recognize ASCII directly when parsing string fields of
  up to 23 bytes. In a single-core test that parsed and dropped a message
  containing only `/v1/items`, median CPU time fell from 40.51 to 35.79 ns
  per message. The new parser was faster in all eight paired runs. Non-ASCII
  strings still undergo UTF-8 validation.
  [Workload, controls and measurements](docs/evidence/inline-string-cpu-20261207/README.md)
- Protobuf reflection now preserves an entire map entry when its closed enum
  value is unknown. Receiving an unknown value for an existing key leaves
  the previous typed value intact. Parsing and merging retain the rejected
  entry for reserialization, including when using a descriptor without a pool.
  [Edition 2024 support](docs/edition-2024.md#exclusions-blocking-a-full-2024-claim)
- Native static and watched balanced channels can dial plaintext DNS names.
  New dials resolve the named target, and HTTP CONNECT can forward the hostname
  to a proxy. Requests retain the selected URI authority.
  [Transport controls](docs/guides/transport-controls.md#request-origin-and-dial-target)
- The native `pick_first` resolver supports the optional gRFC A61 connection
  attempt delay. The default is 250 ms. Failure of the latest in-flight
  attempt advances the race while older handshakes can still complete.
  [Configuration and bounds](docs/guides/transport-controls.md#race-resolved-addresses)

<a id="release-0-2-3"></a>

## 0.2.3 / 0.1.2 (2026-12-04)

Published from signed tag `v0.2.3` at `f1677ea`.
[GitHub Release](https://github.com/mingley/pure-protobuf/releases/tag/v0.2.3) · [Verified registry archives](docs/release-readiness.md#published-versions)

| Crate | Published version | Changes for consumers |
|---|---|---|
| `pbrs` | `0.2.3` | Regenerate bindings to use cached-child forwarding in segmented output. Use `Config::skip_debug_for` when supplying your own `Debug` implementation. |
| `pbrs-grpc` | `0.1.2` | Handles comma-joined binary metadata from intermediaries, supports per-endpoint request origins and reduces copying on eligible native and gRPC-Web paths. |
| `protobuf-tonic` | `0.1.2` | Aligns the Tonic adapter's runtime and build dependencies with `pbrs 0.2.3`. |

Applications with checked-in generated Rust should rerun their existing code
generation step to pick up generator changes. Cargo build-script users get the
new output on rebuild. The native metadata fixes apply when the runtime is
updated. See the [matched-codec TCP results](docs/benchmarks/native-data-20261123.md)
for measured transport workloads and the [gRFC inventory](docs/grfc.md)
for the supported feature set.

### Changes

- Require `pin-project-lite 0.2.19` or later in the compatible 0.2 series for
  native gRPC. The workspace lock now fetches an available release so fresh
  offline consumers can resolve after `cargo fetch --locked`. Upstream yanked
  0.2.17 and 0.2.18 after correcting pinning macro checks.
  [Upstream release notes](https://github.com/taiki-e/pin-project-lite/blob/v0.2.19/CHANGELOG.md)
- Reduce native server memory requests on bounded response channels by sizing
  the initial batch buffer to the producer's capacity. In the four-reply
  loopback case the server requested about 3.4 KiB fewer bytes per RPC. The
  128-reply control requested fewer bytes with roughly one added allocation.
  [Measurements against the previous server and Tonic](docs/evidence/grpc-matched-endpoints-20261203/README.md#smaller-response-batch-reservation)
- Select the source IP for native client connections with
  `Endpoint::local_address(Some(ip))`, or pass `None` to clear an inherited
  bind. Balanced channels can use the same setting through
  `ChannelConfig::local_ip_address`. [Example and scope](docs/guides/transport-controls.md#select-a-client-source-ip)
- On native Linux clients and servers, enabling HTTP/2 keepalive also applies
  its acknowledgement timeout to TCP writes (gRFC A18). Existing explicit
  channel and environment overrides retain precedence.
  [Configuration and examples](docs/guides/transport-controls.md)

- Reuse the base64 output buffer when writing binary gRPC metadata and status
  details. Replacing a 256-byte binary value requested 352 bytes across two
  allocations, down from 694 bytes across three on Rust 1.100.0.
  [Measurement and reproduction](docs/evidence/binary-metadata-20261203/README.md)
- Decode padded base64 metadata and status details in one pass. Padded and
  unpadded values keep their existing validation rules.
- Decode repeated binary gRPC metadata when an HTTP intermediary joins the
  values with commas. Decoded iteration preserves their wire order.
- Reduce the cost of encoding streaming replies and uploads by keeping the
  batch buffer in place between messages. Failed encodes still roll back.
- Send an eligible native protobuf prefix and large shared field in one HTTP/2
  DATA frame when the peer permits. A vectored write copies only the prefix.
- Share the native receive buffer when only the gRPC envelope crosses a DATA
  boundary and the identity body meets the size and retention thresholds.
- Encode segmented gRPC-Web text responses into their final base64 buffer,
  keeping at most two pending input bytes between segments.
- Forward eligible cached singular child messages into segmented protobuf
  output. The generated encoder can retain the original child wire bytes.
- Remove one allocation when deleting ASCII or binary gRPC metadata. Header
  names keep their case-insensitive matching and input validation.
- Add `Config::skip_debug_for` and the matching plugin option for custom
  `Debug` implementations on selected generated messages and enums.
- Support per-endpoint request origins in static and watched gRPC channels.
  A watched origin change reuses the existing connection to the same endpoint.

## 0.2.2 / 0.1.1

Coordinated patch versions: `pbrs` (`0.2.2`), `pbrs-grpc` (`0.1.1`), and
`protobuf-tonic` (`0.1.1`). Both adapters require the new core at runtime and
build time. Existing public API compatibility and qualification boundaries
remain intact, with additive public APIs (`ChannelConfig::tcp_user_timeout`
/ `ChannelConfig::tcp_user_timeout_duration` and streaming `TowerBody`) and
the Rust `1.100.0` toolchain pin (`rust-toolchain.toml`, while MSRV remains
`1.85` for `pbrs` / `pbrs-grpc` and `1.88` for `protobuf-tonic`).

- Reduce client and server per-call work with shared load-balancer snapshots,
  lazy request context, inline cancellation guards, fewer clock reads, and
  simpler Tonic/Tower dispatch.
- Add direct slice decoding and shared-byte encoding paths for messages.
  Encode the gRPC prefix and payload into one buffer where supported.
- Batch stream output and improve large-message framing and HTTP/2 staging.
- Pool gzip and deflate engines and remove redundant decoder resets while
  retaining reset-on-return, later gzip-member resets, and bounded pools.
- Avoid allocating storage for an empty repeated field's mutable slice while
  preserving existing buffers and reserved capacity.
- Avoid unused parent backing for owned maps of scalar-only messages when the
  enclosing schema is limited to singular scalars and such maps. Mixed
  schemas keep their shared backing for eager descendants.
- Preserve Rust 1.85 compatibility, the documented copy policy for unselected
  shared byte fields smaller than 4096 bytes, and TLS connection metadata
  across the new paths. Explicitly selected `ProtoBytes` fields keep sharing
  input, and application metadata overrides remain authoritative.
- Align `protobuf-tonic` with the new core dependency; its public adapter API
  is unchanged.
- Stream uploads, replies and trailers through the Tower server adapter.
- Allow Tonic mounts with middleware that returns a non-cloneable service.
- Reuse validated canonical wire bytes for packed `int64` fields.
- Check exact generator target names through the existing file index.
- Reuse frame sizes and send buffers for fully queued client uploads.
- Plan code generation by source file so each target shares eligibility checks.
- Shrink native server RPC state after extracting headers and context.
- Encode protoc plugin responses directly into a single sized buffer.
- Reuse a ready connection for a timed RPC when the direct client has one slot.
- Update health status in place when no snapshot is held. Repeated status and
  absent-name updates leave health watchers idle.
- Borrow connection context until an admitted server RPC builds its request.
- Copy the final small bytes payload directly during borrowed-slice parsing.
- Keep the first dynamic parse table in the parse context. Leaf messages
  and recursive messages with one descriptor avoid a heap vector.
- Encode packed booleans as a single bulk append of canonical bytes.
- Share field spellings between the generator's collision checks and
  emitters, and reuse the bindings when emitting map decoders.
- Add a per-channel TCP user timeout for native Linux client sockets.
- Move an owned RPC path into the handler when there is no outbound observer
  or response hook, saving a copy on unary and streaming server calls.
- End the Tower response body at the headers for a trailers-only gRPC
  rejection, matching tonic's body shape.
- Prepare only the selected fresh-encode pool in the development-loop
  benchmark, reducing unrelated setup work in instruction samples.
- Remove `tracing/release_max_level_debug` from `pbrs-grpc` (gating `h2_backend`
  `trace!` / `trace_span!` logs behind the opt-in `h2-trace` feature instead)
  and relax exact `=` patch pins on `pbrs-grpc` dependencies to standard semver
  caret ranges.

See the [November 17 follow-up](docs/evidence/safe-hotpaths-20261117/README.md)
and [benchmark results](docs/benchmarks.md) for
source-specific checks, measured costs, and remaining losses. The
[release checklist](docs/release-readiness.md) records publication evidence.
This patch keeps the existing profiles and qualification boundaries.

## pbrs-grpc 0.1.0 / protobuf-tonic 0.1.0

First non-prerelease `0.1.0` versions of `pbrs-grpc` and `protobuf-tonic`,
paired with `pbrs` **0.2.1**. See [implementation status](docs/status.md) and
[support policy](docs/support-policy.md) for supported surfaces and
qualification boundaries.

### pbrs-grpc 0.1.0

#### Retries, hedging, and binary logging (gRFC A6 / A16)

- Enforce strict gRFC A6 `grpc-retry-pushback-ms` ABNF syntax (`0` or
  `[1-9][0-9]*`), rejecting redundant leading zeros as malformed pushback that
  halts retries.
- Commit unary `hedgingPolicy` races on ordinary initial response `HEADERS`:
  immediately cancel in-flight sibling attempts with `RST_STREAM(CANCEL)`, stop
  launching scheduled hedges, and guard winner selection with a single atomic
  CAS.
- Emit `ServerTrailer` binary log entries when a peer rejects a call before
  request upload completes; distinguish peer `CANCELLED` trailers from
  client-initiated `Cancel` events on streaming calls; deduplicate local
  streaming `Cancel` entries across `CallHandle::cancel`, `StreamSender` drop,
  and `Streaming<T>` drop; and record `Cancel` when a unary `Streaming<T>` is
  dropped before trailers or when a unary call is cancelled before logger setup.

#### Streaming memory bounds and framing

- Track HTTP/2 stream send-buffer drain end-to-end (`poll_send_drained`) so
  compressed server downloads reclaim their encode workspace without
  unconditional yields or higher ledger caps.
- Coalesce compressed closed client uploads into bounded 256 KiB slabs
  (`OutBatch::new_closed_upload`) while preserving pre-send codec and budget
  error ordering.
- Stage multi-chunk large identity frames in `FrameReader` (`VecDeque<Bytes>`)
  for a single exact contiguous assembly after full payload arrival without
  reserving from an untrusted length prefix, and release decoder staging
  buffers immediately at terminal stream state.

### protobuf-tonic 0.1.0

- Reserve `serialized_size()` bytes upfront in `ProtobufEncoder::encode`
  (bounded by `MAX_PROTOBUF_MESSAGE_BYTES`, `0x7fff_ffff`) before writing into
  Tonic's `EncodeBuf`.
- Expose additive `BufferSettings` constructors and accessors across
  `ProtobufCodec`, `ProtobufEncoder`, and `ProtobufDecoder`, and enforce the
  same 2 GiB wire-size bound in `prost_to_pbrs`.

## 0.2.1 / 0.1.0-alpha.3 — 2026-11-12

Coordinated release of `pbrs` **0.2.1**, `pbrs-grpc` **0.1.0-alpha.3**, and
`protobuf-tonic` **0.1.0-alpha.3**. Both gRPC crates remain pre-release
previews while sustained soak and comparative qualification continue; see
[implementation status](docs/status.md) and
[release readiness](docs/release-readiness.md).

### pbrs 0.2.1

#### Packaging and runtime profiles

- Split Cargo features into `std`, `codegen`, `reflect`, `json`, `text`, and
  `conformance` (all enabled by default for source compatibility), and gate the
  `protoc-gen-pbrs` and `conformance` binaries with `required-features`.
  Runtime-only consumers using `default-features = false` (optionally adding
  `json` or `text`) skip compiling the code generator, bundled conformance
  bindings, and unused format dependencies.
- Add an explicit `alloc-only` runtime feature and `Config::alloc_only(true)`
  code generation for native binary messages on supported bare-metal targets
  (`target_os = "none"` with 32-bit and pointer compare-and-swap atomics). Host
  code generation stays `std`, and `std` wins when features unify. Reflection,
  JSON/text formats, gRPC transports, and the `rust_out` ABI remain `std`-only;
  see the [alloc-only guide](docs/guides/alloc-only.md).

#### Code generation and storage controls

- Add [`Config::owned_message_fields(true)`](docs/guides/codegen.md#owned-nested-message-fields)
  for eager nested-message materialization on full-traversal workloads, and
  [`Config::boxed(path)`](docs/guides/codegen.md#box-selected-nested-fields)
  for heap-allocating selected singular child messages while preserving standard
  accessors.
- Add [`Config::bytes(paths)`](docs/guides/bytes.md) to back selected `bytes`
  fields with shared `ProtoBytes` (`bytes::Bytes`), valid generated defaults,
  shared payload slicing across matching generated parents, and shared-byte
  merge forwarding through typed mutators.
- Add [`Config::btree_map(paths)`](docs/guides/maps.md) for deterministic,
  key-sorted `TreeMap` storage with typed map views and mutators.
- Add [`Config::safe_message_defaults(true)`](docs/guides/codegen.md#safe-generated-defaults)
  so generated message bindings compile inside `#![forbid(unsafe_code)]` crates
  without unsafe zeroed `Default` initialization.
- Expand `prost-build` and `tonic-build` migration parity on `Config`:
  `extern_path`, `type_attribute`, `message_attribute`, `enum_attribute`,
  `field_attribute` (including cold storage and comma-bearing attributes),
  `client_attribute`, `server_attribute`, `client_mod_attribute`,
  `server_mod_attribute`, `disable_comments`, `disable_comments_for(paths)`,
  `skip_debug`, `retain_enum_prefix`, `enable_type_names`, `type_name_domain`,
  `compile_well_known_types`, `include_file`, `file_descriptor_set_path`,
  `protoc_arg`, `emit_rerun_if_changed`, `build_client`, `build_server`,
  `use_arc_self`, and `codec_path`.
- Add selective metadata and format emission (`emit_reflection`, `emit_json`,
  `emit_text`, `no_reflect`), shared multi-file descriptor pools
  (`shared_descriptor_set(true)`), automatic multi-file `google.protobuf` WKT
  deduplication, Tonic-shaped native stubs (`tonic_compat(true)`), and Prost
  stub generation (`pbrs::codegen::prost_stubs`).
- Qualify generator-owned runtime, framework, and prelude paths so schemas
  naming `Send`, `Arc`, `Default`, `Some`, `T`, or lowercase `pbrs`/`std`/`core`
  compile cleanly; emit `Self_` for `SELF` enum values; reserve `View`/`Mut`
  companion names; resolve `_view` accessor collisions; and add an optional
  sixth `default_view` argument to `impl_generated_message!`.

#### Formats, reflection, and conformance

- Ship `google.protobuf.FieldMask` in `pbrs::wkt` with canonical camelCase
  ProtoJSON parsing and serialization, plus typed `Any::from_msg` and
  `Any::to_msg` helpers.
- Fix ProtoJSON round-trips for nested map messages, including recursive and
  imported children across singular, repeated, map, and `oneof` containers, and
  preserve explicit JSON/text flags through builder serialization.
- Stream text-format parsing and serialization without intermediate syntax
  trees.
- Support a [defined subset of Protocol Buffers Edition 2024](docs/edition-2024.md)
  in descriptors and generated consumers, including fail-closed `CLOSED` enum
  wire validation across singular, repeated, and map fields and selected
  `int32` typed extensions.
- Harden wire and runtime corner cases: preserve proto2 required-field checks
  across message merges while keeping explicit unvalidated merge paths, retain
  `MiniTable` groups and unknown fields, bound parser and `rust_out` arena
  group/map recursion, repair 32-bit (`i686`) lazy string/bytes empty-tag
  defaults, preserve unrelated duplicate-key winners on map removal while
  updating existing lookup indices in place, invalidate packed-field caches
  before fallible custom decode conversions, and reject malformed descriptor
  package/symbol names at load time.

#### Performance and wire runtime

- Add a table-driven wire parser for larger schemas while keeping hot inline
  loops for small messages, inline common varint decoding with architecture-gated
  NEON/SSE2 bulk varint helpers, check canonical one-byte tags directly in
  repeated-field runs, and validate eligible self-recursive messages over
  borrowed slices.
- Adopt a hybrid map layout with sorted unique-key equality for indexed maps,
  transfer owned byte buffers (`Vec<u8>`, `Box<[u8]>`, `Cow::Owned`) without
  payload copies, share parsed descriptor pools process-wide, emit compact Rust
  byte-string literals for `FILE_DESCRIPTOR_SET`, and trim small/medium string
  encode instructions. See [benchmark results](docs/benchmarks.md) and the
  [runtime/codegen measurement record](docs/evidence/runtime-and-codegen-20261029/README.md)
  for measured gains and remaining losses.

### pbrs-grpc 0.1.0-alpha.3

#### Ecosystem, gRPC-Web, and client/server APIs

- Add optional `prost` (`pbrs_grpc::codec::prost`), `tower`
  (`Router::into_tower_service` and `Channel::tower_unary`,
  `tower_server_streaming`, `tower_client_streaming`, `tower_bidi`), and `tonic`
  / `tonic-gzip` (MSRV 1.88) features so existing Prost messages, Tower/axum
  layers, and Tonic services interoperate on the native transport.
- Add the optional `grpc-web` feature for HTTP/2 `application/grpc-web` and
  base64 `application/grpc-web-text` unary and server-streaming calls, with
  bounded text decoding, pre-dispatch compression validation, and opt-in CORS
  preflight and response-header controls (`ServerConfig::grpc_web_allow_origin`,
  `grpc_web_allow_any_origin`, `grpc_web_cors_response_headers`).
- Stamp Tonic-shaped `TcpConnectInfo`, `UdsConnectInfo` (Unix), and
  `TlsConnectInfo` extensions onto incoming requests before interceptors and
  handlers run, alongside existing `Rpc`/`Request` peer accessors.
- Add `Endpoint` (`from_static`, `from_shared`, `connect_lazy`, `origin`,
  `executor`, `balance_list`, `balance_channel`) and `Channel::request_scheme()`,
  preserving per-endpoint executors and full URI authorities across static and
  watched balanced channels while draining replaced subchannels cleanly.
- Add read-only raw metadata accessors (`Metadata::get_raw`,
  `Metadata::get_all_raw`) for inspecting wire `HeaderValue` entries while
  keeping reserved protocol headers hidden, and enforce ASCII case-insensitive
  `-bin` suffix checks on metadata writes and removals.
- Add first-class `grpc.reflection.v1alpha` (`V1AlphaServerReflectionServer` and
  `build_v1alpha`) alongside `v1`, plus per-call and out-of-band ORCA load
  reporting (`pbrs_grpc::orca`).

#### TLS portability, security, and compression

- Scope the built-in `rustls-graviola` provider to `x86_64` and `aarch64` so
  `pbrs-grpc` builds and passes plaintext and caller-configured rustls mTLS CI
  on 32-bit `i686` Linux (Rust 1.85 and stable).
- Add `ServerTls::from_rustls` and `ClientTls::from_rustls` for caller-owned
  rustls configurations and providers (enforcing ALPN `h2`), OS root trust via
  the `native-roots` feature (`ClientTls::native_roots`), CRL revocation checks,
  SPIFFE verification, `ServerTls::optional_mtls`, TLS session resumption, and
  handshake observers.
- Add optional `zstd` message compression via `ruzstd` (`zstd` feature, MSRV
  1.87) and opt-in adaptive HTTP/2 flow-control windows (`adaptive_window`).

#### Retries, deadlines, and lifecycle hardening

- Harden A6 retry and hedging execution: supervise hedge attempts, honor
  invalid and negative `grpc-retry-pushback-ms` trailers, prevent unary and
  server-streaming retries after committed response headers or upload resets,
  map non-200 HTTP and CONNECT proxy errors per the gRPC HTTP fallback table,
  and preserve Channelz hedge stream accounting.
- Record unary client binary-log cancellations from call provenance and record
  consumed `StreamSender::fail` aborts in streaming binary logs without
  allocating cancellation state on unpolled drops.
  [Known hedging and binary-log boundaries](docs/release-readiness.md#retry-and-binary-log-claims)
  remain.
- Round `grpc-timeout` wire values upward when switching units, check local
  deadline and keepalive clock arithmetic for overflow, reject signed timeout
  headers, prioritize ready shutdown signals over queued accepts with Tokio
  cooperative budget consumption, stop A43 authorization policy watcher threads
  when providers drop, maintain one health `Watch` per active round-robin
  connection, and restore `UnwindSafe` / `RefUnwindSafe` on cancellation
  handles.

#### HTTP/2 engine, resource bounds, and performance

- Embed a customized HTTP/2 transport backend with indexed dispatch and
  cancellation wakes, coalesced server connection wakes, static header/status
  fast paths, least-loaded direct pool picking, zero-allocation first-value
  metadata lookup and `traceparent` parsing, and `Bytes::split_to` large-frame
  chunking. See the scoped
  [benchmark comparisons](docs/benchmarks.md#compare-pbrs-with-tonic-and-prost).
- Reuse bounded serialization, gzip output, and decoded stream buffers (capped
  at 4 MiB per buffer and 16 MiB process-wide), reserve up to 1,024 queued
  small DATA events per default client connection (one per stream when no
  explicit `data_frame_budget` is set), and credit discarded small-frame debt
  on subsequent reads.
- Reject overflowing transport byte counters and unrepresentable outbound frame
  lengths, release rejected or reset outbound payload owners outside HTTP/2
  engine locks, repair stream-pointer provenance under strict Miri, exercise
  the shipping HTTP/2 receive codec in CI fuzzing, and require `pbrs` `0.2.1`
  at runtime and build time.

### protobuf-tonic 0.1.0-alpha.3

- Require `pbrs` `0.2.1` at runtime and build time (Tonic `0.14+`, MSRV `1.88`).
- Add `prost_to_pbrs`, `pbrs_to_prost`, and `ConversionError` for single-buffer
  wire conversion between `prost::Message` and `pbrs` message types without
  extra payload copies.
- Reduce `ProtobufDecoder` buffering to a single owned `Bytes` parse, preserve
  peer connection metadata across Tonic service bridges, and build from checked
  descriptor sets without requiring `protoc` for downstream consumers.

### Release qualification

Successful `main` CI runs can rehearse exact-commit crate packaging, CycloneDX
SBOM generation, and GitHub build-provenance attestation automatically without
uploading to crates.io. Tagged publication additionally verifies that the
signed annotated tag targets the exact CI-tested commit and exchanges GitHub's
OIDC identity through crates.io Trusted Publishing; see
[the release policy](docs/RELEASE.md).

Sustained resource and recovery qualification remains open. Supported
boundaries and known gaps are tracked in
[implementation status](docs/status.md) and [the parity record](docs/parity.md).

---

## 0.2.0 / 0.1.0-alpha.2 — 2026-09-28

- **`pbrs` 0.2.0:** Expand public descriptor structures for edition and option
  fidelity, ship bundled conformance descriptor fallbacks so core builds do not
  require `protoc`, and pass official `conformance_test_runner` v35.1 through
  Edition 2023 (5,631 binary/JSON and 909 text cases).
- **`pbrs-grpc` 0.1.0-alpha.2:** Build internal service bindings from checked
  descriptor sets without requiring `protoc`, add `HTTPS_PROXY` / `NO_PROXY`
  HTTP CONNECT tunneling, and align `pbrs` `0.2.0` runtime and build
  requirements.
- **`protobuf-tonic` 0.1.0-alpha.2:** Build from checked descriptor sets without
  requiring `protoc` and update runtime/build dependencies to `pbrs` `0.2.0` on
  Tonic `0.14`.

## 0.1.0 / 0.1.0-alpha.1 — 2026-09-05

- Initial crates.io release of the `pbrs` Protocol Buffers runtime and code
  generator (`0.1.0`), alongside initial preview releases of `pbrs-grpc`
  (`0.1.0-alpha.1`) and `protobuf-tonic` (`0.1.0-alpha.1`).
