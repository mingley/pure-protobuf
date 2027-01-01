# Unsafe code and target assumptions

Use this guide when changing message layouts, wire access, ownership or
synchronization. Each contract identifies what callers must establish and
which checks can catch regressions.

## 1. Review policy (QG-01)

The workspace denies `unsafe_code` by default. Both libraries deny
`unsafe_op_in_unsafe_fn`. Keep exceptions local to the reviewed primitive.

- Give each unsafe block, unsafe function and unsafe trait implementation a
  nearby `// SAFETY:` explanation. State what is initialized, which allocation
  is live, who may read or write it, and who drops it on success or unwind.
  Account for bounds, alignment, provenance and target-specific assumptions.
- Document new sites here before or with the implementation. Require a
  reviewer other than the author to approve the safety argument.
- Run strict-provenance Miri on affected kernels before merge. A failure
  blocks the change. Check §6 for the actual CI scope and run missing checks
  explicitly. Record the revision, toolchain, target, commands and logs for
  any qualification claim. Passing tests cover only the exercised cases.

## 2. Google generated runtime

When linking Google bindings to the [runtime](../src/runtime.rs), run
[`prepare_rust_out`](../src/codegen/rust_out.rs) on the fresh
`protoc --rust_out` directory before including it. This adjusts the mutable
proxy signatures. The native generator needs no adjustment.
[Build steps](upb.md#prepare-google-generated-bindings) ·
[Compiler pin](../vendor/google/PIN)

### 2.1 Generated layouts

[`MessagePtr<T>`](../src/runtime/layout.rs) holds a raw `*mut MsgData` and
a phantom type. Copying it grants no ownership or mutation rights. Use
the [inner accessors](../src/runtime/layout/owned.rs) for generated types.
Only `MessageMutInner` pairs the pointer with a borrowed arena. A view
can refer to a tree, an owner or a verified child slice.

`OwnedMessageInner` can retain a [verified frame](../src/runtime/canonical.rs).
[`Root`](../src/runtime/arena/root.rs) publishes a finished message and its
arena as one pointer. It relies on `Arena` being one nullable `Rc`. Keep the frame
alive while shared views can still borrow it. Before granting mutable
access, materialize the tree and retire the owner's wire view.

Raw wrappers require a live, aligned message of the declared type throughout
the borrow. A mutator needs exclusive access, including through parent and
child aliases. Only a generated mutable accessor can prepare a `ChildMutPtr`
for its parent. Tie `as_view` and `reborrow` to the receiver borrow.
Only consuming `into_view` can transfer the original message lifetime.
The shared default `EmptyMsg` stays immutable. Its null table marker
must never be dereferenced.

### 2.2 Tables and slots

Build [MiniTables](../src/runtime/mini_table.rs) from the matching generated
descriptors. Link the destination exclusively, in generator field order,
with submessages and closed enums in their respective lists. Finish linking
before readers use the tables. The `Send` and `Sync` pointer wrappers depend on
immutable metadata that outlives every message and view. Generated code
retains it for the process lifetime. The scalar dispatch table and list
of required or nested fields depend on the original descriptors. Use
`MiniTable::new` for hand-built tables and finish edits before publication.
With [generated extension checks](upb.md#validate-strings-and-extensions),
`build_mini_table_with_extensions` uses the same descriptor and allocation.
Each table borrows one sorted static slice of extension policies built
from the same descriptors as the bindings. Verified extensions keep their
29-bit field numbers. Explicitly unchecked declarations follow with bit 31
set. The generator validates the numbers and map keys before encoding them.
Older slices contain only verified entries. An absent number carries no policy.

[Extension registration](../src/runtime/extension.rs) borrows the generated
host's MiniTable to check manual and pool registrations against its declarations.
The unsafe `AssociatedMiniTable` implementation must publish the aligned,
immutable table only after linking. The generated getter uses `OnceLock`
and keeps the allocation alive for the process. Registration rejects null,
borrows the returned pointer only during the call and stores only getters.

Field indices address `FieldKind` slots. Up to four fit inline. An
unallocated tail represents absent fields. Growth can move slots, so
keep pointers only to separately owned payloads. Match the
slot type to the linked field before reading it. `Empty` represents absence.
Normalize implicit defaults on assignment, preserve negative floating zero
and explicit defaults, and clear siblings when selecting a oneof case.

### 2.3 Arena allocation and ownership transfer

[Arena](../src/runtime/arena.rs) keeps a releasable `Rc<ArenaInner>` in a
`Cell`. Allocation, ownership bookkeeping and transfer require exclusive
control across threads. Moving a generated owner transfers that control.
Shared readers must never touch non-atomic borrow or reference counts.

- The root and the first child, array and map occupy separate
  [places](../src/runtime/arena/place.rs) at fixed addresses in the `Rc`.
  A value is built there, never moved in. Fill an empty place completely
  and derive message pointers from its `UnsafeCell`.
- An owned replacement parse can discard the whole tree. Invalidate
  every raw handle to the old arena first. A mutable proxy clears its own
  message in place because its siblings still need the arena.
- A thread may cache up to [eight empty roots](../src/runtime/arena/spare.rs).
  With a sole strong owner, drop the internal weak link first. Overflow
  storage may stay with a whole message's root once its lists are empty. Require `Rc::get_mut`
  to succeed before caching. Empty every place to release all payloads.
  [Reuse tests](../src/runtime/arena/reuse_tests.rs) check that external
  observers prevent recycling. Unused storage is not scrubbed.
- Later messages, arrays and maps are nodes in the arena's
  [chunks](../src/runtime/arena/bump.rs). Chunks never move or run
  destructors. Lists own the node contents, so `bump` must stay the last
  field of `ArenaInner`. Initialize a node completely before linking it and
  drop each one once. Relink only private links and drop iteratively. Extra
  byte headers stay in stable boxes.
- Field slots may also live in chunks. `FieldSlots::Arena` owns the values,
  not their memory. A copy moves to the heap or to its own arena's chunks.
  A pointer to a slot is invalid once the slots grow.
- Fusion moves the donor's chunks to the target, even when the donor's root
  cell stays behind. A donor that the target retains and that has no nodes
  keeps its chunks, which then live as long as the target. A recycled root keeps at most one 16 KiB chunk, after
  its lists are empty.
- Unsafe `Arena::fuse` requires control of both arenas and all donor handles.
  Exclude concurrent access, retire the donor message and bind surviving
  pointers to the destination's lifetime and mutation rules. Retain the
  donor's populated roots in a flat list. Redirect weak collection owners,
  including arrays on previously transferred roots, before later adoption.
  Self-fusion leaves ownership unchanged. A reused donor gets fresh storage.
- To adopt a generated child, consume its owner, obtain its pointer through
  `UpbGetMessagePtrMut` and its arena through `UpbGetArena`. Fuse before
  publishing the child. The donor then drops with its storage transferred.

#### String and byte storage

- A short singular value lives in its `FieldKind::Inline` slot. Return a
  view into the actual slot and end that borrow before moving or replacing
  it. Copy incoming bytes before mutation, even on self-assignment.
- [`StringOwners`](../src/runtime/layout.rs) retains long singular values
  in immutable `Arc<[u8]>` storage. Match the `ByteIndex` owner by address
  only. An independent value uses its field index. A shared frame uses
  a checked offset to the LEN prefix. Bounds-check both the prefix and
  payload. Release the frame when its last shared field is replaced or
  cleared. Clones keep independent edits.
- `FieldKind` is `repr(u8)` so that a [short value](../src/runtime/layout.rs)
  can be built as one 16-byte block. Its tag must stay the discriminant of
  `Inline`, and every byte must be initialized.
- `FieldKind::Bytes` needs a live `Vec<u8>` header in stable storage or
  the static empty header. Release only matching edit storage. A clone
  must retain or deep-copy every payload, including mixed edited arrays.

[ByteRun](../src/runtime/byte_run.rs) owns immutable repeated bytes or
strings. Validate tags, lengths and required UTF-8 before publishing a run.
Fixed records require `count * width == wire.len()` and a canonical prefix
within each record. Short runs reserve zero range starts for unused
slots. Even empty payloads start after the tag and length. Reuse wire only
for canonical records of the matching field. Variable ranges must fit
`u32` and stay inside the owned bytes. Gathering disjoint spans must
exclude unrelated fields.

A parsed message with one list builds its run
[in place](../src/runtime/canonical.rs) through `RunFrame`, a C layout of the
matching `Frame` variant. Initialize the tag, field and run before borrowing
them. Reset the frame if filling the run fails. Constant assertions check
the layout, so keep them next to any change of `Frame`.

A windowed run holds the shared frame and up to three ranges within the
first 255 bytes of its records. Check that the records lie inside that frame.

[Materialization](../src/runtime/decode/verified.rs) may reuse verified UTF-8
and required-field checks only for the original schema and a fresh target.
It writes values straight into slots. Refresh the slot pointers after
anything that can grow or borrow the message. The
[cursor](../src/runtime/cursor.rs) reads up to 16 bytes at once, so test
`has_window` first. Derive every cursor from the whole input, never from a
narrower slice. It may read past the current message, but never past
the input. Compare the final position with the message's end.
Verified repeated records are contiguous. Ordinary merges must still
[handle interleaving](../src/runtime/decode/strings.rs) and retain
complete fields before a parse error.

#### Deferred messages

After mutable access, a parsed message can keep its verified frame and
[a short list of edits](../src/runtime/layout/deferred.rs) in place of slots.
Children opened for edits are parts of the same frame. Follow these rules:

- Reach slots, strings and unknown fields through `resolved`, `resolve`,
  `data` or `data_mut`. A deferred message has none of its own.
- Building in place needs exclusive access and the owning arena, or a frame
  with nothing but singular scalars and strings. A shared reader publishes
  a private arena through `Root` instead. It must never
  allocate in the message's arena, whose counts are not atomic. The private
  tree stays authoritative and lives as long as the message.
- The first child or collection that a reader asks for gets its own private
  arena. It is a copy of the unchanged frame, so nobody may write to it.
  Look for an edit or a tree first. `settle_for` replaces it for edits.
- An edit remembers where its field starts in the frame. Use that position
  only with the frame it was found in, and drop it with the frame.
- A child of more than 32 bytes stays deferred as a part of the frame, with
  one level less than its parent. Its range must come from a verified
  message inside that same frame.
- A frame of up to 26 bytes lives inside its owner as a
  [`Short`](../src/runtime/short.rs). Moving the owner moves the bytes, so
  bind every view of them to a borrow of the owner.
- Views into the frame or an edit stay valid while readers build the tree.
  Only exclusive access changes the list or drops the frame.
- Encode from the frame only with at least as many levels left as its
  verification allowed. Deeper children go through the tree.
- Oneofs always use the tree, because setting one clears its siblings.
- The [slot builder](../src/runtime/decode/verified.rs) has a version for
  input that nothing has checked. It must do what verification does before
  it uses a slot's index, because an absent field accepts wire type seven.
  A child that stays deferred still needs its own verification.

Readers can use an untouched run directly. [Edits](../src/runtime/list.rs)
publishes edit slots on demand, once, through an atomic pointer. A racing
reader that loses drops its own copy. Exclusive access may publish slots
that live in the arena. A `ByteIndex` stores an address solely as an identity token.
Match it against the retained run and check the index before lookup. Never
cast it back to a pointer. Clones can share the run, but need independent
edits and must retain the run while any index refers to it.

A string or bytes value of up to 14 bytes that is added to a list lives in
its slot. A view of it borrows the list. Growing the vector or replacing
the slot needs exclusive access, which ends every such view first.

### 2.4 Raw collections and views

[Parsed maps](../src/runtime/map.rs) retain immutable key bytes. Each
index position addresses an entry in the same order. Confirm a match by
comparing the full key. The first edit or raw borrow publishes a separate
vector through `OnceLock`. Subsequent lookups use this vector. Preserve
the original keys until arena drop for outstanding readers.

[List](../src/runtime/list.rs) holds repeated slots. Its first slots may lie
in the arena, and it moves to the heap when it outgrows them. Find that arena
through the list's owner, which fusion updates, and only with exclusive
access. Slots need no destructor. Raw access counts borrows and panics on a
conflict. Generated proxies hold exclusive or shared access already, so they
skip the count. Do not keep a pointer to a slot across a push or a value
conversion, which can run user code that grows the list.

[SharedSlots](../src/runtime/slots.rs) protects map entries with `RwLock<Vec<_>>`. Concurrent immutable reads use `try_read`.
Writes use `try_write`. Conflicts, including reentrant writes, panic
immediately. Poison recovery takes the guard, so mutations must leave valid
contents through unwind. The lock protects the vector only.

Raw [repeated](../src/repeated.rs) and [map](../src/map.rs) constructors
require matching element types and a live arena. Carry the generated
[KernelCodec](../src/runtime/collection.rs) unchanged through reborrows and
iterators. Wrap only live, non-null messages. Convert `MessageViewInner`
and `MessageMutInner` using the generated `From` implementations. Values and
borrowed map keys can outlive a guard. Keep owners live and exclude writes
throughout each view. Mutators need exclusive access and the owning arena.

Resolve the current arena before adopting children. Complete fallible
conversions and release user-owned byte inputs before mutating a slot.
For owned map setters, keep the last occurrence of each key in wire order.
Publish the collection only after initializing all its entries.

[Decoding](../src/runtime/decode.rs) requires exclusive access. Keep each
recorded map alive through duplicate-key resolution, even on partial parse
failure. Finish borrowing keys before compacting entries. Retain the last
value per key. Check required fields after merging children.

Encoding, copying and [comparison](../src/runtime/compare.rs) may follow
only live slots reachable from borrowed messages. Compare repeated values
in order and maps by key. Release collection guards before descending into
child comparisons and respect the recursion budget.

### 2.5 Reflection and enums

[Reflection](../src/runtime/reflect.rs) relies on the unsafe traits
`AssociatedMiniTable` and `AssociatedMiniTableEnum` for matching metadata,
`UpbGetArena` for the owning lifetime and `UpbGetMessagePtr` and
`UpbGetMessagePtrMut` for valid shared and exclusive access respectively.

For `transmute_copy` on scalar, string or bytes fields, `TypeId` must
identify the exact type. Preserve slice metadata and the borrow lifetime.
Move primitive keys and values out of a matching `Option<T>` exactly once
using an `Any` downcast.

The enum tag requires `TryFrom<i32>`, `Into<i32>` and `View<'a, T> = T` for
every lifetime. Expose only a successfully constructed `T`. Width cannot
establish enum validity. The unsafe `Enum` implementation must report the
schema's known numbers. Open enums retain unknown numbers. For closed
enums, check the linked table and preserve unknown values as unknown wire,
including packed and expanded values. Preserve a whole map entry for an
unknown or wrong-wire closed-enum value.

### 2.6 Raw slices

`StringView::as_ref` returns an empty slice for zero length or a null pointer.
Otherwise the caller must prove the full range lies in one live allocation,
contains initialized bytes, fits `isize::MAX` and stays immutable for the
chosen lifetime. The raw pair carries no lifetime of its own.

### 2.7 The fixed kernel

With the `fixed-kernel` feature, the [facade](../src/facade/mod.rs) replaces
the runtime above, and only this section applies to it.

- `message_layout!` is the only source of a type's `FIELDS` and `TABLE`.
  Accessors index `FIELDS` with the numbers that protoc wrote, and trust its
  kinds and offsets.
- An [owner](../src/kernel/owned.rs) points to a counted block. Clones share it.
  Take mutable pointers only from an owner that is unique, which `edit` sees to.
- An owner of up to 16 bytes of checked input may have no block yet. The first
  look builds it and publishes it once, with a compare and swap. Never change
  the bytes in the owner after that, because someone may still borrow them.
- `edit` can move the message. While generated code holds a pointer to a child,
  use `edit_in_place`.
- A string, list or child that is adopted keeps its block alive through the
  block of its new parent. Never store a pointer without that link.
- A message may write to a [buffer that it keeps](../src/kernel/block.rs), so it
  has to be the only owner. Input that others can see is kept for reading only.
- [Moving a whole message](../src/kernel/take.rs) copies its root and empties the
  source, so that nothing in the shared block has two owners. The source must be
  the root of a block without other owners. A block keeps at most one other
  block, and a block that is kept keeps none. That bounds memory and recursion.
- Later chunks are freed first. A record that frees something else is in front
  of the chunk that stores it.
- Copies of up to 32 bytes read 32. Pass them the stored pointer, not one from
  a slice, and only to memory of a block, which has padding at its end.

## 3. Strings

[ProtoStr](../src/string.rs) is transparent over `[u8]`. Reinterpreting
the slice preserves length and lifetime. All byte patterns are valid.
Validate UTF-8 where required by the schema and before exposing `&str`.

The [owned form](../src/string.rs) of a `ProtoString` uses a `repr(u8)` tag.
Zero selects `Inline` with zero length. Keep the length within `INLINE_CAP`,
30 bytes on 64-bit targets and 26 bytes on 32-bit targets. The heap variant
contains an initialized, uniquely owned `Vec<u8>`. Lazy parsing may choose to
inline fewer bytes.

On 64-bit targets, setters build a short value in registers.
[`ProtoString::inline` and `ProtoBytes::inline`](../src/lazy.rs) transmute six
initialized words to the value. The words follow the field order that
`repr(usize)`, `repr(u8)` and `repr(u32)` fix, with transparent wrappers
between them:

| Value | Word 0 | From byte 8 |
| --- | --- | --- |
| `ProtoString`, up to 30 bytes | 2, the tag of `StrRepr::Owned` | Zero tag byte of `Repr::Inline`, length byte, payload |
| `ProtoBytes`, up to 34 bytes | 1, the tag of `BytesRepr::Wire` | Zero four-byte tag of `WireInner::Inline`, payload, start byte (zero), end byte |

- Change these words together with any variant, field, `repr` or inline
  capacity. The transmute checks only the total size. Debug assertions and the
  [length tests](../src/lazy.rs) check the content.
- The caller checks the length first, because the length byte is trusted
  afterwards. Payload words are little-endian on every target.
- An empty value uses the `Empty` variant instead. Targets with other pointer
  widths build the enum normally.

## 4. Generated storage and wire access

### 4.1 Lazy windows

[Wire](../src/lazy.rs) owns every window. Its `repr(u32)` inner enum has
three representations. Keep `start <= end <= current_window.len()` for
each relative subrange. A parser's parent slot and input slice must describe
the same bytes. Empty windows release their backing.

| Storage | Required bounds and lifetime |
|---|---|
| Inline | A detached payload fits `Wire::INLINE` bytes, the size of `Bytes` plus two. Copy initialized bytes and keep both `u8` offsets within that buffer. |
| Private | Hold one reference to the [SharedBuf](../src/shared_buf.rs). Check addition and conversion to `u32` before storing absolute offsets. Private frames over `u32::MAX` are unsupported. |
| Shared | Slice immutable `Bytes`. The saturating `root_len` guides retention only. A caller's view can pin a larger allocation. |

`LazyMsg::from_validated_wire` requires complete validation of the exact
retained child, including nested depth and group boundaries. Preserve this
condition through lazy materialization. Use the checked parser for untrusted
input. An edit discards the old wire before exposing mutable access.

`SharedBuf` has no weak references. The holder of every outstanding reference
may free the bytes without a locked instruction, because nobody else can add
one. A run of fields takes its references in one update. `Shares` hands them
out and gives back the rest, also on an error. Dropping a repeated string or
bytes field returns the references of neighbors with the same buffer
together. Read each slot once and forget it. The check that a generic element
is `LazyStr` or `LazyBytes` compares `TypeId` values and may only cast a type
to itself.

`Wire::lend` gives a generated parser a parent slot that owns no reference.
The parser may read, clone or window a populated slot. It must never replace
or take it. Hand-written callers must not pass other closures.
`Wire::with_window` lends a borrowed window of its parent in the same way. The
callee only reads it, and the window must not outlive the parent.

`LazyMsg::read_child` reads a small child from checked input and keeps no
wire for it. The wire of an unedited ancestor covers the child. An edit
reaches the child through that ancestor, which drops its wire first.

### 4.2 Packed fixed-width scalars

The [fixed codec](../src/packed.rs) byte casts apply only to `u32`, `i32`,
`f32`, `u64`, `i64` and `f64` on little-endian targets. These types have no
padding and accept every bit pattern, including NaNs. Assert the wire width
equals the element size. Custom codecs cannot enable the cast with a flag.

- An immutable read may borrow the payload in place on little-endian targets
  when its address is aligned for the element. Keep the owning window in the
  same field and copy the values before an edit. Inline payloads use aligned
  words.
- Reject partial elements. Reserve enough additional elements before
  deriving the destination pointer. Copy disjoint ranges as bytes so an
  unaligned input is valid. Publish the new length only after initialization.
- For encoding, check the byte count multiplication and keep the shared
  `from_raw_parts` slice within the source allocation and borrow lifetime.
  Big-endian targets convert elements with `from_le_bytes` and `to_le_bytes`.

### 4.3 Packed varints

Validation permits overlong encodings. Reuse requires minimal varints and
a lossless conversion to the field's wire representation. Unsigned and
ZigZag 32-bit values must fit 32 bits. `int32` needs correct sign extension.
Normalize booleans to zero or one. After mutation encode the edited values.
A single small integer or a short run of one-byte booleans can borrow a
static slice. Editing takes the ordinary owned path and invalidates cached
bytes. A reference to a static value can never become a mutable slot.
See [normalization tests](../src/packed/wire_tests.rs) and §11.

### 4.4 Zeroed defaults

[zeroed_message](../src/rt.rs) requires every field, including cold storage,
to be valid, droppable and semantically empty at all-zero bits. Review each
generated configuration on the relevant compiler and target.

- Numeric zero and `false` are valid. `OptBool(0)` means absent. Check
  explicit numeric presence layouts separately. Never generalize this to
  arbitrary `Option<T>` or use `Option<bool>` for zeroed absence.
- `ProtoString` and `ProtoBytes` explicitly select `Empty = 0`. A zeroed field
  must never construct a live `Arc` or `Bytes` owner. See §3 for owned strings.
- `Repeated` and `Packed` start with a `repr(usize)` tag. A list or an edited
  fixed-width run keeps its vector in the message. Other packed fields keep a
  box. `Empty = 0` must stay explicit, because a zeroed `Vec` or `Box` is
  invalid and an all-zero field must have nothing to drop.
- `Map` and `LazyMsg` use nullable boxes for empty storage, and so does the
  slot for grouped fields. The first write to a grouped field creates its box.
  The cached encoded length of an empty message is zero.

## 5. Caches and publication

`CachedSize32` stores sizes below `u32::MAX`. Larger values remain dirty
and the full result stays `u64`. Each atomic cache reserves its maximum
value for a miss. Relaxed operations synchronize no other state. Invalidate
affected caches, including enclosing messages, before returning a mutator
or changing fields, unknowns or packed values. Keep cache state out of
equality.

In `std` builds, the [packed caches](../src/packed/store.rs) hold two vectors
inline. Both are valid in every state and have no allocation until ready. A
reader finishes its vector, then moves the state from empty to moving with
one compare-exchange. Only that thread writes the slot, runs no other code
and stores ready with Release. The others drop theirs and wait for ready
with Acquire. Edits need exclusive access. `Sync` requires `E: Send + Sync`.

In `std` builds, [RaceCell](../src/once.rs) publishes lazy children under the
same protocol with one slot. Constructors may run more than once and may
unwind or reenter before publication. Losing values drop outside the cell.
`RaceCell::write_ready` initializes a cell in place through a raw pointer. The
memory must be writable, uninitialized and not yet shared.

In the [alloc-only publication cell](../src/alloc_cell.rs), concurrent and
reentrant constructors may run more than once. Publish a fully initialized
box with a Release compare-exchange. Readers and losing publishers acquire
the winner. Drop or return each losing candidate once. Shared access keeps
the winner live. Exclusive extraction and drop clear the slot before reclaiming
the box. `Send` requires `T: Send` and `Sync` requires `T: Send + Sync`.
Preserve the owned value's unwind bounds.

The [legacy default registry](../src/gen_support.rs) may share erased
pointers only to immutable process-lifetime `Send + Sync` values. Protect the
registry with its mutex and recover the exact type by `TypeId`.

## 6. Qualification

### 6.1 What runs in CI

- [Kernel Miri](../.github/workflows/miri-kernels.yml) runs the HTTP/2
  selection on PRs matching its backend and helper paths. The
  [runner](../scripts/miri-grpc-kernels.py) rejects empty test groups.
  Manual dispatch adds core, generated, selected-byte, ordered-map and
  publication-cell checks. A change confined to `src/runtime/` needs an
  explicit run. Enforcing the aggregate `miri` result requires a repository
  status rule.
- [Compatibility](../.github/workflows/compatibility.yml) runs on manual
  dispatch. `miri-sanitizers` exercises core, runtime, i686 defaults,
  selected Google suites and HTTP/2 under Miri. Linux ASan with leak
  detection uses `-Zbuild-std` for the core and gRPC libraries and the
  runtime integration suite. Inspect `compatibility-sanitizer-logs`,
  including failures. See §9 for target coverage.

### 6.2 Fuzzing and budgets

The [campaign](../scripts/fuzz-campaign.sh) discovers [targets](../fuzz/Cargo.toml)
for `wire`, `descriptors`, `formats`, `grpc_wire`, `varint_diff` and `h2_frame`.
Compatibility requests 300 seconds each. [Full CI](../.github/workflows/ci.yml)
also runs the HTTP/2 frame smoke test. For a local harness check, use one
target for at most five minutes, e.g. `./scripts/fuzz-campaign.sh --seconds 60 --target wire`.

The kernel has targets of its own in [`fuzz/kernel`](../fuzz/kernel/Cargo.toml):
`kernel` runs edits through Google's bindings and the native ones,
`kernel_parse` compares every parser engine with reflection, and `kernel_edit`
compares changed messages with plain Rust values. Half of their runs give every
value an allocation of its own (`kernel::block::scatter`), so that the address
sanitizer sees accesses that stay inside a chunk. Miri runs the same programs as
tests.

Record toolchain, seed and actual CPU time per target. Preserve
`fuzz-campaign-logs` and `fuzz-crashers`. Commit minimized crashers under
`fuzz/corpus/<target>/` and add deterministic regressions. Triage every
failure without loosening the limits.

The adopter packet (QG-08) requires at least 24 CPU-hours **total** across
wire, JSON, text, HTTP/2 and gRPC framing. The separate proposal for
`wire`, `descriptors` and `formats` is 24 CPU-hours **each** and remains
unapproved. Record approval, approver, date, cap and targets before starting
a sustained, cloud or billed campaign. Smoke runs cannot establish either
budget.

### 6.3 Reproduce focused checks

Use nightly with Miri and `rust-src`. For the Google suites, build the
[pinned protoc](../scripts/build-pinned-protoc.sh) first.

```sh
export RUSTUP_TOOLCHAIN=nightly
export MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance"
cargo miri test --locked -p pbrs --lib
cargo miri test --locked -p pbrs --test runtime --test upb_kernel
python3 scripts/miri-zero-defaults.py
python3 scripts/miri-grpc-kernels.py
PROTOC="$PWD/target/pinned-protoc-build/protoc" \
  cargo miri test --locked --manifest-path tests/rust_out_conformance/Cargo.toml \
  --features formats extensions::
PROTOC="$PWD/target/pinned-protoc-build/protoc" \
  cargo miri test --locked --manifest-path rust_out_shared/Cargo.toml \
  --lib --test accessors_map_test --test accessors_repeated_test --test message_copy_merge_test
PROTOC="$PWD/target/pinned-protoc-build/protoc" \
  cargo miri test --locked --manifest-path v4_parity/rust_out/Cargo.toml \
  --features fixed-kernel --test suites message_copy_merge_test
cargo miri test --locked -p pbrs --features fixed-kernel --lib kernel::tests::moves
```

## 7. Native gRPC and HTTP/2

### Stream storage and retirement

- The [admission and response tests](../pbrs-grpc/src/h2_backend/proto/streams/retirement_tests.rs)
  use a `Waker` with a static vtable. Every callback ignores the null data
  pointer. Wake and drop are no-ops. The first clone on the polling thread
  can simulate SETTINGS, HEADERS or a reset through a thread-local peer.
  It probes both locks first and returns the peer to thread-local storage
  so that dropping the peer cannot block on the same mutex.
- During final response registration the counted stream reference keeps
  the key live. Drop the store borrow and unlock before dropping the old
  waker or cloning its replacement. Resolve the key again and check for
  a response or terminal state before installing the new waker. An unused
  replacement must outlive the guard on early return.
- The Linux [stream mutex](../pbrs-grpc/src/h2_backend/proto/streams/lock.rs)
  grants exclusive `UnsafeCell` access with Acquire/Release synchronization.
  Private futex calls borrow a live, aligned `AtomicU32` at a stable address.
  The mutex is `Send + Sync` for `T: Send`. A guard can move for `T: Send`
  and be shared for `T: Sync`. Unlock even on unwind. Other platforms use
  the standard mutex.
- `Stream::init_at` requires aligned vacant storage. Write every field before
  forming a reference. In the [store](../pbrs-grpc/src/h2_backend/proto/streams/store.rs),
  check the key, bounds and occupied variant before projecting the selected
  slot. Avoid a mutable borrow of the whole slab. A cached pointer expires
  on relocation, removal or conflicting reborrow. Reacquire after helpers
  that touch the same slot, including capacity release and terminal cleanup.
- Payload destructors can reenter the connection. Detach retired frames to
  owners outside both engine guards so they drop after unlocking, including
  on unwind. Keep rejected DATA in an outer owner until acceptance. Transfer
  ownership to the queue before waking the connection.

### Frames, HTTP names and headers

- [Frame reads](../pbrs-grpc/src/h2_backend/codec/framed_read.rs) return
  disjoint slices. Reclaim space only through `BytesMut`. A held frame can
  share storage during `Pending`. Keep oversized backing history through
  smaller frames until rollover. Append only initialized input bytes.
- Append the five-byte gRPC prefix and nine-byte HTTP/2 header with checked
  slice operations. For a segmented [frame](../pbrs-grpc/src/wire/encode.rs),
  separate the first segment and transfer the remaining vector once. Keep
  the total length equal to the sum of all segments. Retain shared payloads
  until the last send or replay owner drops.
- Cache compression input as complete `Vec<u8>` allocations. A codec can
  replace a `BytesMut` with a small suffix. Clear and convert it back to a
  vector before checking capacity. Idle stream buffers above 64 KiB require
  an append-only codec and a lease for the full capacity. Drop the idle
  buffer before releasing its charge.
- [Header recycling](../pbrs-grpc/src/h2_backend/frame/headers.rs) moves
  or drops each owning field once, including dynamic request pseudo-headers.
  Park only the emptied allocation. Reinitialize every field before
  `assume_init` or deallocate with the original layout. Apply the same rule
  to pooled map boxes. Avoid reentering a borrowed thread-local slot.
- Cache only complete, validated header blocks. A replay must pass the
  current size limit and preserve content length. A cached POST carries
  its own shared map, scheme and compression facts. Move that handle into
  the stream's request before recycling the frame. Other consumers restore
  the owned fields. A frame crossing workers never depends on a local pool.
- `StandardPost` borrows the authority until admission. The resulting
  frame must own it or refer to process-lifetime text. Validate the
  method path before sending. Check pseudo-headers as well as ordinary
  fields before reusing an encoding. Sensitive headers bypass replay.
  Empty trailers cannot supply a status, even when a pool holds a map.
- `BytesStr::as_str` relies on immutable, UTF-8-checked input. Server HTTP
  names use `Cow<'static, str>`. Retain cached URI components in a
  `OnceLock`, clone requests through `http` and compare the actual text
  before borrowing a static name. Never use a freed address as identity.

### Cancellation, local caches and Linux calls

- [RpcCancel](../pbrs-grpc/src/rpc_cancel.rs) initializes its `ManuallyDrop`
  owner on every path and takes the `Arc` once at drop. Recycle only after
  the last sender leaves and no other strong reference remains. Waiters own
  their registrations and references. Cancellation and final closure wake
  all waiters outside the registration lock. Drop unrecycled state on thread
  teardown.
- `LazyExt` publishes through `OnceLock`. Mutation needs exclusive access.
  Channelz socket slots belong to one thread. Do only non-reentrant updates
  while borrowed. Move evictions out before running destructors.
- Linux socket options borrow a live descriptor and correctly sized C value
  for the syscall. Check CPU indices against the affinity mask before setting
  bits. Pass the initialized mask and its actual size to `sched_setaffinity`.

## 8. Benchmarks and fixtures

- Counting allocators forward pointers, sizes and layouts to the same system
  allocator. Counters must never allocate or inspect returned memory.
  [Allocator checks](../bench/devloop/compression/README.md) cover alignment,
  zeroing, reallocation and release.
- For `getrusage` and clock probes, match the target C ABI and keep the
  initialized output buffer live through the call. Read results only on
  success. The RPC context-switch counter requires 64-bit Linux and rejects
  negative counts. A mock cannot verify the host ABI.
- The [benchmark arena](../bench/devloop/cells/arena.rs) is single-threaded.
  Capture each aligned chunk base once, check alignment and bounds before
  pointer arithmetic, and never reuse a live range. Reset requires exclusive
  access. Copy valid UTF-8 before unchecked string conversion.
- In `testdata::InlineVec` expose and drop only the initialized prefix. Its
  length must fit `u8`. Moving elements to the heap transfers ownership once.

## 9. Target coverage

| Check | Scope |
|---|---|
| Compatibility `target-matrix` | Runs core and runtime tests on i686 Linux. Compile-checks the library and tests for big-endian s390x Linux. |
| [i686 zero defaults](../scripts/miri-zero-defaults.py) | Interprets generated defaults and group controls under Miri. Requires nonempty, complete selections. |
| [gRPC i686](../.github/workflows/grpc-i686.yml) | Checks feature combinations and exercises TLS selection, plaintext RPC and a portable caller. |
| Exclusions | Big-endian execution and MemorySanitizer need separate evidence. A little-endian fallback test checks the conversion algorithm only. |

## 10. Regression checks by change

- [Proxy tests](../src/codegen/rust_out.rs) check receiver lifetimes.
  [Arena](../src/runtime/arena.rs) and [slot tests](../src/runtime/layout.rs)
  cover root transfer, owner replacement, self-assignment and oneof clear.
  [Generated map tests](../rust_out_person/tests/roundtrip.rs) check that
  only the last value of each key transfers, in wire order.
- [Runtime tests](../tests/runtime.rs) exercise arena growth, fusion, donor
  reuse, unaligned packed input, endian fallback and zeroed defaults.
- [Kernel tests](../tests/upb_kernel/map.rs) check invalid enum numbers.
  The [generated collection regressions](../rust_out_shared/src/enum_map_regression.rs)
  cover concurrent readers, clone, fusion and edits. Include `--lib` in
  the Google command in §6.3 to run them alongside the integration suites.
- For HTTP/2, test split headers, size limits, held frames across `Pending`,
  replay, cancellation and retirement. Check exactly-once release with
  reentrant destructors and on unwind. Exercise both compression caches
  with a shifted `BytesMut`, including one with a live alias.

## 11. SIMD varints

[cont_mask16](../src/wire.rs) receives a live `&[u8; 16]`. SSE2 on x86-64
and NEON on AArch64 load exactly those bytes at any alignment. All later
operations stay in registers. The NEON weight constant and vector have the
same size and all bit patterns are valid. Other architectures use scalar
code. Bit `i` always records byte `i`'s continuation flag.

- Begin at a value boundary. A varint is too long only if its first ten
  bytes all continue. Each 64-byte window marks the end of every such
  run and carries its last runs of one, two, four and eight
  continuations into the next. A nonempty input must end with a terminator.
- Decode only values whose terminator is in the 64-byte window. Check every
  possible tenth byte in the window before appending any of its values. On
  overflow stop at the start of the window. The scalar loop then appends
  the values before the bad one and reports it. A repeated width must match
  the continuation pattern of every complete group.
- Loads near the end of the input move back into the slice and shift. They
  use checked indexing, as do all writes to the output vector.
- `Pext` proves at run time that the CPU has BMI1, BMI2, LZCNT and POPCNT.
  Only `Pext::detect` creates one. `bulk_decode_pext` takes it as an argument
  and `_pext_u64` works on registers only. Every other CPU, and every build
  without `std`, takes the portable path. Tests run both on the same input.
- Compare with scalar decoding across continuation masks, alignments,
  widths, truncations and overflow boundaries.

## 12. Codec for Prost structs

[protobuf-tonic/src/fast](../protobuf-tonic/src/fast) reads and writes the
structs that Prost generates. The code that `FastMessage` derives has no
`unsafe`. It calls hidden safe functions, which must stay sound for any
argument.

- **Reading.** A `Cur` holds `p <= end`, both inside one live, initialized
  slice. Only a caller that has checked the remaining length may move `p`.
- **Reading in place from Tonic's buffer.** Only taking a `Bytes` value may
  touch the buffer during a decode. The result must start at the address
  being read, or the decode ends without another read.
- **Writing back to front.** The writer fills scratch memory downwards, so
  `p..end` is always initialized. `ensure` makes room for the largest key and
  value before each store, including stores that touch free bytes below them.
- **Writing in place.** Reserve the full computed length first, and advance
  the buffer only over bytes that were written. A Prost type may write fewer
  bytes than it announced.
- **BMI2.** Call the `pdep` writer only after the CPU check.
- Run `cargo +nightly miri test -p protobuf-tonic --lib fast::` and the
  [differential tests](../tests/prost-swap) after a change.
