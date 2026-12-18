# Unsafe and Target-Dependent Invariants in pbrs

Every unsafe operation needs a local `SAFETY` explanation. This reference
records the shared layout, lifetime, and target assumptions those explanations
depend on. Read the relevant section when changing a low-level primitive;
run the corresponding safety checks after changing an invariant.

An invariant written here is a review obligation, not proof that all callers
satisfy it. In particular, passing plugin-generated conformance does not
qualify the separate Google `--rust_out` runtime. See
[compatibility status](codegen-compatibility.md) for known failures and
[fuzz evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/fuzz-2026-09-28.md) for the recorded campaign.

---

## 1. Safety Policy: Why `unsafe_code = "deny"` Instead of `forbid`

Pure-protobuf enforces `#![deny(unsafe_code)]` at the workspace level and `#![deny(unsafe_op_in_unsafe_fn)]` in `src/lib.rs`.

It intentionally does **not** use `#![forbid(unsafe_code)]`. `forbid` cannot be relaxed for specific audited modules or items, but `pbrs` needs small, reviewed unsafe primitives for wire-speed parsing and Google `rust_out` application binary interface (ABI) compatibility.

Those unsafe primitives exist for four reasons:

1. **ABI interoperability (`src/runtime.rs`).** `protoc --rust_out` generated code for Google protobuf v35.1 with the upb kernel ABI expects C-compatible struct representations (`#[repr(C)]`), raw message pointers (`*mut MsgData`), and static MiniTable pointers (`MiniTablePtr`).
2. **Zero-copy byte/string projections (`src/string.rs`).** `ProtoStr` is a `#[repr(transparent)]` wrapper over `[u8]`. It can reinterpret wire byte slices immediately, without UTF-8 revalidation or heap allocation.
3. **Hardware-accelerated memcpy for packed fixed-width scalars (`src/packed.rs`).** On little-endian targets, fixed32/sfixed32/fixed64/sfixed64/float/double wire bytes match native in-memory layout bit-for-bit. That allows direct `copy_nonoverlapping` memcpy operations.
4. **Fast zeroed message initialization (`src/rt.rs`).** Flat generated message layouts are designed so an all-zero byte pattern is a valid default message. This allows `std::mem::zeroed` initialization without per-field branching.

### Policy Enforcement Bar

Every `unsafe` block or `unsafe fn` must have a nearby `// SAFETY:` comment. The comment must state:

- the exact preconditions required before entering the block;
- the invariants maintained while the block runs;
- why undefined behavior (UB), out-of-bounds access, aliasing violations, and use-after-free are impossible.

Code without a satisfactory `// SAFETY:` rationale is rejected in code review.

Miri, AddressSanitizer (ASan), and LeakSanitizer (LSan) are scheduled qualification tools, not proofs of memory safety. A successful run and its exact toolchain/artifact are required before claiming their coverage.

---

## 2. MiniTable & Runtime Invariants (`src/runtime/`)

`src/runtime.rs` re-exports the `src/runtime/` modules (`arena`, `array`, `decode`, `encode`, `extension`, `layout`, `map`, `mini_table`, `reflect`), which implement the Google protobuf `__internal::runtime` upb kernel ABI. This lets generated code from `protoc --rust_out`, such as `rust_out_person`, link against `pbrs`.

### 2.1 Struct Representations (`#[repr(C)]`)

`MessagePtr<T>`:

```rust
#[repr(C)]
pub struct MessagePtr<T> {
    raw: *mut MsgData,
    _phantom: PhantomData<T>,
}
```

- `MessagePtr<T>` is layout-compatible with a raw C pointer.

`OwnedMessageInner<T>`:

```rust
#[repr(C)]
pub struct OwnedMessageInner<T> {
    ptr: MessagePtr<T>,
    arena: Arena,
}
```

- Layout starts with `ptr`, which is 8 bytes on 64-bit targets.
- `arena` follows `ptr` and is `Rc<RefCell<ArenaInner>>`.

`MessageMutInner<'msg, T>`:

```rust
#[repr(C)]
pub struct MessageMutInner<'msg, T> {
    pub ptr: MessagePtr<T>,
    pub arena: &'msg Arena,
}
```

`MessageViewInner<'msg, T>`:

```rust
#[repr(C)]
pub struct MessageViewInner<'msg, T> {
    ptr: MessagePtr<T>,
    _phantom: PhantomData<&'msg ()>,
}
```

### 2.2 Pointer Offsets & Field Slots

`MsgData` stores dynamic runtime state:

```rust
pub struct MsgData {
    pub slots: Vec<FieldKind>,
    pub has: Vec<bool>,
    pub strs: Vec<Box<Vec<u8>>>,
    pub unknown: UnknownFields,
    pub mt: MiniTablePtr,
}
```

Invariant: `slots.len() == has.len()`.

Accessor rules:

- Getters such as `get_i32_at_index` query `self.slot(index)`. If `index >= slots.len()`, the accessor returns `FieldKind::Empty`, which prevents out-of-bounds reads.
- Setters call `set_slot`, which resizes `slots` and `has` when `index >= slots.len()`.
- Oneof exclusivity is enforced by `MiniTable` metadata. Setting a field with `oneof_group != 0` visits every field in that group, sets its `has` flag to `false`, and resets its slot to `FieldKind::Empty`.

### 2.3 Arena Allocation & Fused Arenas

`ArenaInner` owns the raw runtime allocations.

```rust
pub struct ArenaInner {
    msgs: MessageList,
    arrays: StableList<RawArrayInner>,
    byte_blocks: StableList<ByteHeaders>,
    maps: Vec<Box<RawMapInner>>,
    bytes: Vec<Box<Vec<u8>>>,
}
```

#### Pointer Stability Invariant

Each message resides in a heap node containing its `MsgData` and a private
link to the next node. The arena owns the chain through its head and tail.
Growing or splicing the chain leaves the message at its original address.
Each array and each `ByteHeaders` owner lives in a pinned node.
The private node is `!Unpin`. The list can move its owning pins and update
links through `Cell` without taking an exclusive reference to a live payload.
It detaches each successor before dropping a node, so stack use stays
bounded. Maps remain boxed in their owning vector.
[Arena implementation](../src/runtime/arena.rs)

#### String Header Stability

A `FieldKind::Bytes` points to a stable `Vec<u8>` header. The message
and collection edit stores box their headers. The arena pins blocks of
eight, boxes individual headers, or owns a boxed slice. Repeated empty
values can point to the same static `EMPTY_BYTES` and still occupy distinct
slots. A mutation replaces a slot. It can free only its own edit box.

The [parser](../src/runtime/decode.rs) checks tags, lengths and the field's
UTF-8 policy before publishing a header. A lookup or lookahead may choose
how to store a run. Reuse requires an exact match with validated bytes.
A failed merge retains only complete values. No view borrows the input.

A new array can own a chain of immutable blocks through one `Arc<ByteRun>`.
The parser pins each block before taking header addresses and installs the
owner with the slots, including on a failed parse. Each link owns the previous
pin. Only the final owner runs [`ByteRun::drop`](../src/runtime/arena.rs).
Its unchecked mutable access detaches one owning pin at a time. It cannot
move the pinned allocation or its headers. This keeps stack usage bounded.

[`clone_array`](../src/runtime/layout.rs) holds an immutable borrow of the
slots. It can copy their pointers with a cloned owner only when every
nonstatic slot matches the corresponding pinned header in reverse order
and both sequences are exhausted. The only skipped pointers are to
`EMPTY_BYTES`. Each clone gets independent slots and edit storage. Clearing
an array keeps its owner. Arena fusion moves pins without moving payloads.

If the ownership check fails, the clone falls back to copying. Direct slot
copies on this path require every slot to be scalar or unset, or every
slot to use the static empty header. A repeated pointer lookup maps an
exact match to an already owned destination header. Nulls and mixed fields
use the ordinary copy path. When coalescing a long run or equal neighbors,
the source borrow spans validation and copying. Temporary grouping flags
exist only in unpublished destination slots. The destination installs the
boxed slice before taking pointers, and its published buffers never grow.

`InnerProtoString::into_raw_parts` returns that owning arena with its `StringView` instead of leaking the buffer.

#### Pointer Provenance Invariant

`MessageList::push` transfers ownership of each box with `Box::into_raw`
before projecting a pointer to its `data` field. The list keeps raw node
pointers. Splicing writes only the previous tail's `next` field, so it can
preserve an outstanding pointer into that same node's `data`. The owning
list reclaims each node with exactly one `Box::from_raw` in an iterative
drop loop. Stack usage is independent of the number of messages.

`alloc_array` and `alloc_map` derive pointers from their boxes after
insertion. An earlier implementation derived a pointer through a reference
and then moved the typed box. Miri caught that retag in
`map_and_repeated_message_arena_adoption_fusion`.

#### Arena Fusion (`Arena::fuse`)

When a child message is assigned to a parent (`message_set_sub_message`) or inserted into repeated arrays/maps (`message_set_repeated_field`, `message_set_map_field`), `pbrs` fuses the arenas:

```rust
parent.arena.fuse(child.get_arena(Private));
```

`fuse` transfers the donor's message chain in constant time by linking it
to the recipient and clearing the donor's head and tail. The donor can then
own newly allocated messages independently. Arrays and header blocks
transfer one pin at a time. Maps and individual byte headers move with
`Vec::append`. Each transferred collection receives the recipient's weak
owner link. An array restores its weak link before adopting another child.
The total cost of fusion also depends on these collections.

- **No use-after-free.** If the original child handle drops, its arena has already transferred heap ownership to the parent. The child data remains alive as long as the parent message lives.
- **No memory leaks.** When the parent message drops, the parent's arena deallocates all child nodes transitively.
- **Idempotency.** If `Rc::ptr_eq(&self.inner, &other.inner)`, `fuse` is a no-op. This avoids self-append corruption.

The growth and chained-fusion regressions read and mutate pointers after
the donor drops. A native test drops 65,536 transferred nodes on a thread
requesting a 64 KiB stack. [Runtime regressions](../tests/runtime.rs)

#### Raw Collection Adoption

Each arena-owned repeated/map collection holds a `Weak` link to its owner.

A raw mutator that receives an owned submessage without an explicit parent upgrades that link and fuses the child's allocations. It never leaks a boxed `Arena`.

On fusion, moved collections' weak links are updated to the new owner without creating an `Rc` cycle. Pointers into boxed message, array, and map allocations remain valid.

### 2.4 Message Adoption (`adopt_owned_msg`)

`adopt_owned_msg<T>` (`src/runtime/layout.rs`) reads `value: T` as `OwnedMsgHead { raw: *mut MsgData, arena: Arena }` via `ptr::read` on the reference cast.

- **Precondition:** `size_of::<T>() >= size_of::<OwnedMsgHead>()`, else `forget(value)` and `FieldKind::Empty`. `rust_out` owned messages are `{ inner: OwnedMessageInner<T> }` with `ptr` first, so the prefix is `(raw, arena)`.
- **Action:** `forget(value)`, fuse `head.arena` into the parent (or the collection owner's upgraded) arena, record `head.raw` in `FieldKind::Msg`. A null `raw` yields `FieldKind::Empty`.
- **Invariant:** The `ptr::read` moves the `Arena` (`Rc`) out without running `T`'s destructor; fusion transfers heap ownership so the message stays alive while the parent lives.
- **Test anchor:** `map_and_repeated_message_arena_adoption_fusion` (`tests/runtime.rs`) fuses a child arena into a parent, drops the child arena, and reads the adopted scalar and string fields back.

### 2.4.1 FieldKind-to-View Transmutes (`src/runtime/reflect.rs`)

`kernel_fieldkind_to_view`, `kernel_msg_ptr_to_view`/`kernel_msg_ptr_to_mut`, and `kernel_bytes_to_view` build generated-API views with `transmute_copy`, gated on `TypeId` or size equality:

- **Scalar views are identity copies.** `View<'msg, i32>` is `i32` (`src/proxied.rs`), so `transmute_copy(&v)` for the `i32`/`i64`/`u32`/`u64`/`bool`/`f32`/`f64` arms copies the same type. Sound provided the `TypeId` gate matches the arm's type exactly.
- **String/bytes views are reference copies.** `View<'msg, ProtoString>` is `&'msg ProtoStr` and `View<'msg, ProtoBytes>` is `&'msg [u8]` (`src/string.rs`); the transmutes copy the fat pointer bit-for-bit. The header must be static or retained by the live message or arena (see §2.3) and the caller must keep the arena alive for `'msg`.
- **Message views are layout-gated copies.** `kernel_msg_ptr_to_view` builds a `MessageViewInner<'msg, ()>` and transmutes only when `size_of::<View<'msg, T>>()` equals `size_of::<MessageViewInner>()` or `size_of::<*mut MsgData>()`. This assumes generated message view wrappers share that layout; a wrapper with extra fields or a different representation would be misread. Same-size is necessary, not sufficient — reviewers must check the generated wrapper layout, not just the gate.
- **Typed collection enum codec (QG-05).** The unsafe raw map/repeated constructors dispatch on the original generator's `EntityType::Tag`. `EnumTag` requires `__internal::Enum`, `TryFrom<i32>`, and `for<'a> Proxied<View<'a> = Self>`. A private `KernelEnumCodec<V>` constructor captures typed `TryFrom` and `Into<i32>` callbacks. Open enums preserve unknown numbers; closed enums reject them before constructing a value. Its sole representation copy moves a successfully constructed `V` into `View<'a, V>`: the constructor proves these are exactly the same `Copy` type for every lifetime. It does not reinterpret integer bytes, infer enum membership from size, or depend on the enum's representation. The callbacks capture no references, `V` is `'static`, and every view/reborrow carries the codec unchanged; the existing arena lifetime remains attached to the collection view. Both former four-byte insertion heuristics and the removed four-byte view fallback are absent. The raw mutable constructors require `unsafe` because callers must prove typed arena ownership, lifetime, and exclusive access. See [recovery evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/shared-map-recovery.md).
- **Lifetime contract.** All three helpers are `pub(crate) unsafe fn`; callers must ensure the arena (or `bytes` slice) outlives `'msg`. Exclusive `Mut` casts additionally require no outstanding view borrows of the same message.

### 2.4.2 Closed-enum wire validation

Generated closed-enum fields carry a linked `MiniTableEnum` containing their
known wire numbers. The enum table must be built for the correct generated
type, linked exclusively before publication, and remain immutable and alive
for every message using its parent MiniTable. Generated `OnceLock` tables live
for the process lifetime; test-owned tables must be reclaimed only after their
messages and views are gone. Open enums have no closed-enum table.

The decoder checks membership before changing a typed singular field or
repeated collection. Unknown numbers remain unknown wire fields, so typed
length, indexed reads and iteration agree without read-time filtering. Packed
and expanded encodings follow the same rule. An enum-map entry with an unknown
closed-enum value or a wrong-wire enum value is preserved as a whole unknown entry;
it does not replace an existing typed entry. The typed conversion codec remains
a second boundary against constructing invalid Rust enum values. See the
[closed-enum follow-up](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/closed-enum-recovery.md) for exact-source proof
and the remaining kernel compatibility limits.

### 2.5 Unsafe Traits

Each unsafe trait has one required invariant:

| Trait | Required invariant |
|---|---|
| `unsafe trait AssociatedMiniTable` | `mini_table()` must return the valid static MiniTable linked for this type. |
| `unsafe trait UpbGetArena` | The returned `Arena` must outlive the message pointer. |
| `unsafe trait UpbGetMessagePtr` | The returned `MessagePtr` must remain valid for `'self`. |
| `unsafe trait UpbGetMessagePtrMut` | The returned `MessagePtr` must be valid for exclusive mutation for `'self`. |

### 2.6 `StringView` Raw Slices (`src/runtime/layout.rs`)

`StringView { ptr: *const u8, len: usize }` is a C-style pointer/length pair. `unsafe fn as_ref<'a>(self) -> &'a [u8]` returns `&[]` when `len == 0` or `ptr` is null (covering `StringView::empty()`), else `slice::from_raw_parts(ptr, len)`.

- **Caller contract:** for a non-empty view the caller must ensure `ptr..ptr+len` is valid, initialized, and alive for `'a`, with no concurrent mutation. Every raw setter copies through this into an arena-owned `Box<Vec<u8>>` immediately, so the view never outlives the call.
- **Test anchor:** `string_view_empty_reads_as_empty_slice` (`tests/runtime.rs`) covers the null guard and a live round-trip.

---

## 3. String & Bytes Invariants (`src/string.rs`)

### 3.1 `ProtoStr` Layout and UTF-8 Invariants

```rust
#[repr(transparent)]
pub struct ProtoStr([u8]);
```

- **Representation.** `#[repr(transparent)]` guarantees that `ProtoStr` has the same memory layout, size, alignment, and ABI as `[u8]`.
- **Casting safety.** `ProtoStr::from_bytes(bytes: &[u8]) -> &ProtoStr` uses this cast:

  ```rust
  unsafe { &*(bytes as *const [u8] as *const ProtoStr) }
  ```

  The cast is sound because `ProtoStr` has no invalid bit patterns and imposes no validity invariant on the underlying byte slice.
- **Why `[u8]`, not `str`.** Protocol Buffers has edition-specific UTF-8 rules:
  - Proto3 string fields must be verified as UTF-8 on the wire.
  - Proto2 and Edition 2023 with `features.(pb.cpp).string_type = VIEW` / `utf8_validation = NONE` may contain arbitrary binary sequences, including non-UTF-8 bytes such as `0xFF` or `0x80`.
  - `ProtoStr` supports both. The proto3 parser validates UTF-8 eagerly at the wire boundary with `simdutf8::basic::from_utf8`; proto2 permits arbitrary bytes.
- **On-demand validation.** `to_str(&self) -> Result<&str, Utf8Error>` validates with `std::str::from_utf8` when called.

### 3.2 `ProtoString` Small-String Optimization (SSO)

```rust
pub(crate) const INLINE_CAP: usize = 26;

#[derive(Clone)]
#[repr(u8)]
enum Repr {
    Inline { len: u8, data: [u8; INLINE_CAP] } = 0,
    Heap(Vec<u8>),
}
```

SSO invariants:

- `ProtoString::from_bytes` stores up to 26 bytes inline in `data[..len]`.
  Longer inputs use `Repr::Heap(Vec<u8>)`. The parser can request an
  exact heap copy of shorter input through `heap_copy`.
- The inline variant holds a tag, a length byte and 26 data bytes.
  [Layout checks](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/sx-string-storage/README.md#storage-policy)
  cover size and alignment on two targets. No code relies on those sizes.
- The explicit zero-valued `Inline` tag makes an all-zero `ProtoString`
  empty. `clear()` restores `Repr::Inline { len: 0, data: [0; INLINE_CAP] }`.

---

## 4. Lazy Parsing & Packed Repeated Scalars (`src/lazy.rs`, `src/packed.rs`)

### 4.1 Wire Buffer Slicing (`src/lazy.rs`)

`Wire` is a refcounted byte frame plus a window, with two backings:

```rust
pub struct Wire {
    inner: WireInner,
}

enum WireInner {
    Private { buf: Arc<[u8]>, start: u32, end: u32 },
    Shared(Bytes),
}
```

- `from_slice` copies into a private `Arc` frame (only `parse_bytes` shares caller memory via `from_bytes`). Empty values normalize to the static empty so they never pin a large frame.
- `window(rel_start, rel_end)` is zero-copy: it clones the `Arc`/`Bytes` handle and narrows offsets. A window therefore outlives its parent handle by construction.
- **Bounds are fail-closed, not `unsafe`.** Callers must maintain `start + rel_end <= end <= buf.len()`, but the enforcement is `debug_assert` in debug builds plus an ordinary panic on the first out-of-range read in release builds (`Private` records the offsets and panics in `as_slice`; `Shared` panics inside `Bytes::slice`). An out-of-bounds window is a panic (a robustness bug), never an out-of-bounds slice or UB.
- **4 GiB single-buffer cap (PB07-F4, fixed).** `Private` offsets are `u32`; `from_slice`/`window` go through the `u32_offset` helper (`checked_add` + `u32::try_from`) and panic fail-closed above `u32::MAX`. Single ambient parses above 4 GiB stay outside the qualified envelope, loudly.
- **Test anchors (`tests/runtime.rs`):** `wire_window_outlives_parent_frame` (both backings + empty normalization), `lazy_str_span_survives_parent_wire_drop` (windowed span vs. inline copy), `wire_window_past_end_panics_private` / `wire_window_past_end_panics_shared` (`should_panic` fail-closed proofs), plus the PK-09 `parse_bytes_*` pinning tests.

`LazyStr::from_parse_span` handles strings that require UTF-8 validation.

- Up to 23 bytes always fit inline. Longer fields can share an eligible
  caller buffer. Near-whole fields and sparse fields in large frames
  otherwise copy exactly under the PK-15 retention policy.
- For the remaining fields, reuse an existing parent. With no parent,
  a 24–26 byte string with at most 26 bytes following it stays inline.
  Inline ASCII is valid UTF-8. Other inline inputs must pass `require_utf8`.
- `Wire::first_window` builds a new private parent and its first view
  from the same `Arc<[u8]>`. The parser has already sliced the nonempty
  range from `data` and checked UTF-8. The copy preserves every offset,
  the parent starts at zero and `u32_offset` checks all three lengths.
  Existing parents still use their own window bounds and backing offsets.
- Unchecked strings and map entries use separate parse paths. The short
  suffix rule applies only to the checked path above.

### 4.1.1 Arena-backed map and repeated views

Raw map keys are borrowed from the arena-owned entry for the immutable view's lifetime. They are not cloned into permanently leaked allocations on every iteration.

Values inserted through raw map and repeated mutators use stable `Box<Vec<u8>>` headers. Overwritten and removed values are released. `clear()` and arena drop reclaim the remaining values.

The arena keeps the array and any shared immutable blocks alive. See
[header stability](#string-header-stability) for the clone and drop rules.

Returning a view while unsafely mutating the same raw collection would violate the view's exclusive borrow contract. Safe generated APIs prevent that pattern.

Clearing a field can retain parsed and cloned bytes. Shared blocks are
reclaimed after the last owning arena drops. Include this in memory budgets.

### 4.2 Packed Fixed-Width Scalars & Memcpy Preconditions (`src/packed.rs`)

Fixed-width scalar types implement `PackedCodec` with `MEMCPY_SAFE = true`:

- `fixed32`
- `sfixed32`
- `fixed64`
- `sfixed64`
- `float`
- `double`

#### Preconditions for Memcpy

1. **Length divisibility.** `buf.len() % width == 0`. Truncated payloads are rejected with `ParseError` before any pointer operation.
2. **Target endianness.** The Protocol Buffers wire specification requires little-endian (LE) integer encoding.
   - On `#[cfg(target_endian = "little")]`, memory representation matches wire representation bit-for-bit.
   - On `#[cfg(target_endian = "big")]`, memcpy is disabled. The decoder iterates through `buf.chunks_exact(width)` and calls `from_le_bytes`; the encoder emits `to_le_bytes()`.
3. **Plain Old Data (POD) / validity invariant.** `u32`, `i32`, `u64`, `i64`, `f32`, and `f64` have no invalid bit patterns. All $2^{32}$ and $2^{64}$ bit states are valid, including floating-point NaNs, subnormals, signed zeros, and infinities.
4. **Aliasing and capacity.**

   ```rust
   let n = buf.len() / $width;
   let start = out.len();
   out.reserve(n);
   unsafe {
       let dest = out.as_mut_ptr().add(start) as *mut u8;
       std::ptr::copy_nonoverlapping(buf.as_ptr(), dest, buf.len());
       out.set_len(start + n);
   }
   ```

   - `out.reserve(n)` guarantees capacity for `n` additional elements.
   - `buf`, the input slice, and `dest`, the new uninitialized capacity in `out`, cannot alias or overlap.
   - `copy_nonoverlapping` writes `buf.len()` bytes into `dest`.
   - `out.set_len(start + n)` runs only after the memory is fully initialized.
5. **Unaligned source pointers.** `buf.as_ptr()` may point to an unaligned offset inside a network packet. `std::ptr::copy_nonoverlapping` operates on `*const u8` and `*mut u8`, which require only 1-byte alignment. Unaligned source buffers cannot trigger alignment faults or UB.

#### Encode-Side Slice (`from_raw_parts`)

On little-endian targets the private `le_bytes(elems: &[$elem]) -> &[u8]`
in [`fixed_codec!`](../src/packed.rs) provides the same view for the
ordinary encoder and generated sizing and writing. The latter can also
borrow validated wire bytes directly. Empty fields have no output.

- Only `u32`, `i32`, `f32`, `u64`, `i64` and `f64` use this macro.
  Their initialized elements have no padding. The native bytes already
  match the wire, including NaN payloads and signed zero. A custom
  `PackedCodec` cannot opt into this cast by setting `MEMCPY_SAFE`.
- A compile-time assertion equates the codec width and `size_of::<$elem>()`.
  `packed_byte_len` uses checked multiplication, including on 32-bit
  targets (PB07-F2). The byte count comes from the slice itself.
- The pointer stays within the same live allocation. A `u8` needs only
  byte alignment. The shared view borrows the original slice, so safe
  code cannot mutate, reallocate or drop the vector while using that
  view. See the local `SAFETY` comment (PB07-F1).
- Big-endian targets use `packed_bytes()` and the existing per-element
  `to_le_bytes()` conversion for decoded fields.

#### Test Anchors

- [`fixed_run_bytes_borrow_wire_or_initialized_values`](../src/packed/wire_tests.rs)
  checks the borrowed addresses, edits and empty fields. The
  [Miri replay](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-fixed-view-20261212/README.md#compatibility)
  exercises both byte orders and the custom-codec control.
- `alignment_and_endianness_safety` (`tests/runtime.rs`): LE round-trips, unaligned `read_fixed32/64`, float bitcasts incl. NaN, packed unaligned append, ZigZag extremals.
- `packed_fixed_matches_big_endian_fallback_algorithm` (`tests/runtime.rs`): runs the big-endian `chunks_exact` + `from_le_bytes` fallback explicitly on the LE host and requires bit-equality with the memcpy path, since no big-endian runner exists (see §9).

### 4.3 Packed varints and canonical output

A validated run can still contain overlong varints. Before reusing bytes,
the built-in [packed codecs](../src/packed.rs) check the wire representation.

| Field | Condition for reuse |
| --- | --- |
| `int64`, `uint64`, `sint64` | Minimal varints. All 64 bits survive the conversion. |
| `uint32`, `sint32` | Minimal varints that also fit in 32 bits. Wider values must be narrowed. |
| `int32` | Minimal varints with the correct sign extension. |

ZigZag is reversible across the field's width. The built-in boolean codec
normalizes nonzero values to one. Custom codecs opt out of borrowing by
default. After a mutation the writer must use the edited elements.
[Boundary and normalization tests](../src/packed/wire_tests.rs)

### 4.4 Zeroed Message Initialization (`src/rt.rs`)

```rust
pub unsafe fn zeroed_message<T>() -> T {
    unsafe { std::mem::zeroed() }
}
```

Safety invariant: `T` must be a generated message struct whose fields are all valid when represented as all-zero bits (`0u8`).

Verification across field types:

- Scalars such as `i32` and `f64`: all zero bits represent numeric zero (`0`, `0.0`).
- Standard `bool`: Rust represents `false` as `0u8`.
- Optional bool (`OptBool`): standard Rust `Option<bool>` uses niche optimization where `None = 2` and `Some(false) = 0`. An all-zero bit pattern would incorrectly represent `Some(false)`. Pure-protobuf avoids that with `OptBool(u8)`, where `0 = None`, `1 = Some(false)`, and `2 = Some(true)`.
- Pointers and boxes (`Option<Box<T>>`): Rust represents `None` for nullable pointers as all zero bits, meaning a null pointer.
- Lazy strings and bytes (`LazyStr`, `LazyBytes`): `repr(u8)` and `Empty = 0`
  explicitly make zero select the empty variant. Zeroing must never construct
  the `Wire` variant's null `Arc`. Its niche layout previously caused that
  defect on i686 even though native x86_64 tests passed.
- Direct owned strings (`ProtoString`): the private representation has an
  explicit zero `Inline` tag and zero length.
- Explicit numeric presence uses the generated scalar `Option` types checked
  on the recorded compiler/target layouts. This is not permission to zero an
  arbitrary `Option<T>`.
- Collections (`Repeated<T>`, `Map<K, V>`, `Packed<C>`, `LazyMsg<T>`): built on `Option<Box<_>>`, with a null pointer representing empty state.
- `CachedSize(AtomicU64)`: initialized to `0`, the valid serialized length of an empty message.

The [November 2 follow-up](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/readiness-followup-20261102/README.md)
retains the detecting i686 Miri result, field-family audit, and checks of fresh
default/lazy/owned generated consumers. There is no `ZeroInit` trait enforcing
this contract. The unsafe helper's caller must establish validity for the
whole concrete message, including cold fields and nullable owners. Measured
x86_64 lazy wrappers remain 40 bytes each; i686 `LazyBytes` grows 20 to 24 bytes
and `LazyStr` grows 28 to 32 bytes. These are size measurements, not CPU results.

**Test anchors (`tests/runtime.rs`):** `tat_default_is_empty_and_zeroed` (generated `new()` equals `default()` and serializes empty), `zeroed_primitives_are_valid_defaults` (`zeroed_message::<OptBool>()` is `NONE`, `zeroed_message::<CachedSize>()` reads `Some(0)`), `empty_eq_and_zeroed` (`src/packed.rs` unit test: zeroed `PackedI32` is empty and droppable).

---

## 5. Invalidation Safety (`CachedSize` & Dirty Tracking)

### 5.1 Atomic Size Caching (`src/rt.rs`)

```rust
pub struct CachedSize(AtomicU64);
```

Rules:

- `DIRTY = u64::MAX`.
- `get()` returns `None` when the value is `DIRTY`, or `Some(n)` when a cached length is present.
- `set(n)` stores `n` with `Ordering::Relaxed`.
- `dirty()` stores `DIRTY` with `Ordering::Relaxed`.
- `CachedSize` implements `PartialEq` by always returning `true`, so message equality compares semantic field content only.

### 5.2 Dirty Invalidation Invariants

Every generated message mutation must invalidate cached sizes:

1. **Scalar setters.** `set_field(val)` calls `self.cached_size.dirty()`.
2. **Collection mutators.** `field_mut()` dirties `self.cached_size` before returning `RepeatedMut` or `MapMut`.
3. **Clearing.** `clear_field()` calls `self.cached_size.dirty()`.
4. **Lazy objects.**
   - `Packed<C>`: `force_vec()` clears `inner.encoded = OnceLock::new()`, forcing re-encoding.
   - `LazyMsg<T>`: `get_or_insert()` sets `inner.wire = None`, so later serialization encodes the updated message struct instead of stale wire bytes.

**Test anchor:** `invalidation_safety_cached_size_and_dirty_tracking` (`tests/runtime.rs`) walks the full contract — `CachedSize` dirty/set/get, `serialized_len` growth on scalar/repeated/string/map/nested mutation, shrink on clear and on proto3-default reset, packed `OnceLock` invalidation on `push`, and nested in-place mutation visibility after re-serialization.

---

## 6. Sustained Fuzz Campaign Recommendations

Ongoing qualification should cover unsafe invariants, parser bounds, and target-dependent behavior.

### 6.1 Fuzz Targets & Scope

Targets are discovered from `fuzz/Cargo.toml` `[[bin]]` entries by `scripts/fuzz-campaign.sh`, so this table must match that manifest (five targets as of PB-07):

| Target | Scope | Invariants checked |
|---|---|---|
| `wire` (`fuzz/fuzz_targets/wire.rs`, 64 KiB cap) | Binary wire decoder over generated `TestAllTypesProto3`/`Person` plus dynamic messages: varints, tags, length-delimited spans, packed fixed/varint scalars, recursion depth limit. | No panics, no OOB reads, serialize→parse→serialize idempotence for valid messages. |
| `descriptors` (`fuzz/fuzz_targets/descriptors.rs`, 64 KiB cap) | Raw `FileDescriptorSet` decoding, `CodeGeneratorRequest` codegen (bounded files/bytes), cyclic imports, extension resolution. | Bounded recursion/output, safe failure on corrupt graphs, no output path escape. |
| `formats` (`fuzz/fuzz_targets/formats.rs`, 64 KiB cap) | JSON and text-format parsers over proto2/proto3/edition descriptors: arbitrary-precision numbers, WKT conversions, escapes, `Any`/`Struct` expansion. | No panics, bounded allocation, recheck round-trip within output cap. |
| `grpc_wire` (`fuzz/fuzz_targets/grpc_wire.rs`, 64 KiB cap) | gRPC frame decode, gzip round-trip, timeouts, status/metadata, `MessageLimits` enforcement (max 64 frames/input). | Limits honored, frame/payload round-trip equality, no panics. |
| `varint_diff` (`fuzz/fuzz_targets/varint_diff.rs`) | Differential check of `decode_varint`/`decode_tag`/validators against an independent scalar reference. | Bit-exact agreement incl. overlong/overflow/truncated edges. |

### 6.2 Sustained Fuzz Budget (Recorded, Not Approved)

The QG-08 adopter packet requires at least 24 CPU-hours **across** its named
wire, format, HTTP/2 and gRPC targets. The per-target proposal below is a
separate, larger campaign budget. Neither scope is established by weekly
smoke tests or a requested wall-clock duration; completed CPU evidence and
triaged failures are required. This section does not claim either campaign ran.

- **Recorded budget:** **24 CPU-hours per major target**. Major targets are `wire`, `descriptors`, and `formats` (parser attack surface for unsafe-adjacent code); `grpc_wire` and `varint_diff` are minor (narrower scope, differential oracle). Total at this budget: **72 CPU-hours major + best-effort minor**.
- **Approval status: UNAPPROVED — spend blocked.** PB-07 only records the budget. No sustained campaign, cloud job, or billed compute may start without explicit recorded approval naming the approver, date, budget cap, and target list. A short local smoke (one target, ≤5 min, e.g. `./scripts/fuzz-campaign.sh --seconds 60 --target wire`) is allowed to validate the harness only.
- **Artifacts (when approved):** per-target logs under `target/fuzz-logs/` (uploaded by the `fuzz-campaign` job as `fuzz-campaign-logs`), minimized crashers as `fuzz/corpus/<target>/crash-<sha16>.bin` (uploaded as `fuzz-crashers`), plus toolchain/seed/elapsed-CPU rows appended to §6.3. Every crasher becomes a replayable deterministic regression test; crash files are never ignored and limits are never silently raised.
- **Cadence:** the weekly `compatibility.yml` `fuzz-campaign` lane runs 300 s/target smoke by default — it is a smoke, not the sustained campaign, and must never be described as one.
- **Corpus management:**
  - Seed corpus comes from differential binary/JSON/text test fixtures in `tests/fixtures/differential/`.
  - Minimized corpus and crashers are committed under `fuzz/corpus/<target>/`.
- **History (PB-05/PB-06, resolved):** wire campaign found and fixed 1 real bug (`wire.rs` `usize` overflow → `decode_len`, +3 unit tests + `fuzz_parse` seed; post-fix 4.4M execs/181 s, 0 crashes); descriptors/formats found and fixed 3 panics (codegen char-boundary slice, JSON duration truncate, timestamp checked arithmetic incl. day-0/month-13) + 1 text map-default type bug; post-fix formats campaign 1.09M execs/181 s, 0 crashes. All seeds replay clean via `tests/fuzz_parse.rs`.

### 6.3 Dated local proof and remaining limits

On 2026-09-23, against the **dirty** local checkout at `cd9d7bd8`, macOS arm64 nightly `rustc 1.100.0-nightly (e7769602a 2026-08-24)` with `MIRIFLAGS='-Zmiri-disable-isolation -Zmiri-strict-provenance'` passed:

- `cargo +nightly miri test --offline -p pbrs --lib` (38/38)
- `cargo +nightly miri test --offline -p pbrs --test runtime` (14/14)
- `cargo +nightly miri test --manifest-path rust_out_shared/Cargo.toml --offline` (233/233 across 19 original Google shared suites)

Those runs cover pointer use after arena growth/fusion, raw map iteration, and repeated/map ownership, including previously leaking paths. This is local evidence for the current worktree. It is **not** a CI artifact for the committed SHA, a big-endian proof, or a 32-bit proof.

A separate local macOS arm64 run used `RUSTFLAGS='-Zsanitizer=address'` with nightly `-Zbuild-std` and passed the same 38 core and 14 runtime tests. `ASAN_OPTIONS` requested leak detection, but LeakSanitizer support on this host was not independently verified.

The repaired `compatibility.yml` scheduled lane now runs the core, runtime, and 72 targeted original shared tests under Miri. It still needs a successful Linux ASan/LSan run. The lane retains both sanitizer logs even on failure. It runs on schedule or explicit dispatch, not on every release SHA.

The proposed 24 CPU-hours per target remain unapproved and unexecuted.

On 2026-09-24, a fresh macOS arm64 run against clean tracked `main` at `141d604c` used the same installed nightly `rustc 1.100.0-nightly (e7769602a 2026-08-24)` and `MIRIFLAGS='-Zmiri-disable-isolation -Zmiri-strict-provenance'`.

With `CARGO_BUILD_JOBS=2` and one reused, Miri-specific `CARGO_TARGET_DIR=target/pb07-miri`, serial runs passed:

- `cargo +nightly miri test --locked --offline -p pbrs --lib` (39/39)
- `cargo +nightly miri test --locked --offline -p pbrs --test runtime` (14/14)
- `cargo +nightly miri test --locked --offline --manifest-path rust_out_shared/Cargo.toml` (233/233 across 19 original shared suites)

Each run used `-- --test-threads=1`. This supersedes the older dirty-checkout Miri proof for these source files. It is still a local one-architecture run, not a same-SHA scheduled Miri CI artifact, a Linux ASan/LSan result, a 32-bit/big-endian proof, or approval for sustained fuzzing.

On 2026-09-27, a fresh macOS arm64 run against clean tracked `main` at `edd29d78` with installed nightly `miri 0.1.0 (e7769602ac 2026-08-24)` and `MIRIFLAGS='-Zmiri-disable-isolation -Zmiri-strict-provenance'` passed:

- `cargo +nightly miri test --offline -p pbrs --lib` (43/43, including the PK-11 segmented-send unit tests)

The same limits apply: local one-architecture run, not CI proof.

On 2026-09-29 (PB-07), a macOS arm64 (`aarch64-apple-darwin`) run at base SHA `fd4500c6` with installed `cargo 1.100.0-nightly (e8cb624d5 2026-08-22)` / `miri 0.1.0 (e7769602ac 2026-08-24)` and `MIRIFLAGS='-Zmiri-disable-isolation -Zmiri-strict-provenance'`, `CARGO_BUILD_JOBS=2`, isolated `CARGO_TARGET_DIR=target/pb07-miri`, `-- --test-threads=1`, passed:

- `cargo +nightly miri test --locked --offline -p pbrs --lib` (74/74, clean tree)
- `cargo +nightly miri test --locked --offline -p pbrs --test runtime` (26/26, including the 7 new PB-07 anchors: lazy-lifetime, fail-closed window, BE-fallback, zeroed-primitive, and `StringView` tests)

Same limits as all local runs: one architecture (64-bit LE macOS), not a same-SHA scheduled CI artifact, not a Linux ASan/LSan result, not a 32-bit/big-endian proof. The 24-CPU-hour-per-major-target sustained campaign remains unapproved and unexecuted.

PB-07 harness smoke (2026-09-29, not a campaign): the `wire` target built under cargo-fuzz 0.13.2 + nightly and, invoked directly, completed 1,455,131 execs in 61 s with 0 crashes and no new-unit promotion into the repo. `scripts/fuzz-campaign.sh` mishandled this smoke (a relative `--out` resolves the corpus dir against the wrong cwd, and one absolute-`--out` run exited silently after the build) — runner-script issues for QG-02, not target findings, and outside PB-07 write scope.

---

### 6.4 Enum collection recovery qualification (QG-05)

On 2026-09-29, clean detached source `c89608bd2073f2fa7e7d30d7299b1fd08466904c`
passed Miri with `-Zmiri-disable-isolation -Zmiri-strict-provenance` on macOS
arm64: all 19 original shared suites (233 tests), three additional generated
enum-collection regressions, 93 core library tests, 26 runtime tests, and 18
kernel tests. Both closed-enum fixtures exercise rejection of invalid Rust
discriminants; no leak checks were disabled. The same source passed the Linux
original-shared-consumer CI gate. Exact commands, pinned compiler identity,
per-suite results, and hashed transcripts are retained in the
[recovery report](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/shared-map-recovery.md). This proof does not qualify
Linux sanitizers, 32-bit/big-endian targets, or sustained fuzzing.

The separate closed-enum decoding follow-up at `3a7aa128` passed clean-source
ordinary and Miri runs: 233 original shared tests plus six regressions, 96 core
library tests, 26 runtime tests and 18 kernel tests. Ordinary native shared
tests also passed (38). Its [report](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/closed-enum-recovery.md) retains
the commands and hashed transcripts; it does not extend the architecture or
campaign scope of the earlier proof.

## 7. New Kernels and Engines Policy (QG-01)

The upcoming `pbrs-h2` crate (H2-04), `src/runtime/` kernel modules (UK-03/UK-04), and SIMD/table parse kernels (PK-04/PK-06) land under stricter rules than the historical code above because their `unsafe` has no production track record yet:

1. **`// SAFETY:` comments are required** on every new `unsafe` block, `unsafe fn`, and `unsafe trait` impl. Comments must follow the §1 bar: preconditions, maintained invariants, and why UB is impossible. Reviewers reject unsafe code without one, even if Miri is green.
2. **Pre-register invariants in this document.** The landing PR must add or extend a section naming each new unsafe site, its preconditions, and its layout/aliasing argument. Do this before or alongside the code, not after.
3. **PR-time Miri is blocking.** `.github/workflows/miri-kernels.yml` runs Miri on unit tests for every PR touching a kernel path: `pbrs-h2/**`, `src/runtime/**`, `src/table.rs`, `src/packed.rs`, `src/wire.rs`, and kernel fuzz targets. A red job blocks merge. Enforcement also requires marking the job as a required status check in repository settings; the workflow alone only reports it.
4. **Linux sanitizers stay scheduled.** The `compatibility.yml` `miri-sanitizers` lane runs weekly and on manual dispatch. It covers the new crates when they exist and remains the ASan/LSan proof. PRs are not gated on it because `-Zbuild-std` sanitizer builds are too slow for the PR path.
5. **New `unsafe` needs a second pair of eyes.** At least one reviewer other than the author must approve the `SAFETY` argument. This relates to PB-07, which qualifies the invariants on additional targets.

The shipping HTTP/2 backend is embedded in `pbrs-grpc/src/h2_backend`, rather
than a separate `pbrs-h2` package. The Miri workflow selects its actual lock,
stream-store, outbound-owner retirement, header, frame, cancellation, extension
publication and HTTP helper tests and rejects an empty group. The scheduled
sanitizer lane includes `pbrs-grpc --lib`. Configured jobs are not evidence of
a successful run; qualification needs their results at the measured revision.

### Embedded stream mutex and call ownership

- `h2_backend::proto::streams::lock` uses an atomic state word and a Linux
  futex. Successful acquisition has Acquire ordering; release publishes
  writes before another guard acquires the value. `UnsafeCell<T>` is accessed
  only through the exclusive guard. The mutex is Send/Sync for `T: Send`.
- A shared guard exposes `&T`, so the guard must require `T: Sync` for Sync.
  `PhantomData<&mut T>` carries that auto-trait constraint without changing
  runtime storage. Moving a guard requires `T: Send` and is valid for the
  owner-independent futex. Unit checks include a Send-but-not-Sync `Cell`,
  contended updates, cross-thread guard transfer and unwind release.
- The futex word is an aligned `AtomicU32` inside a live borrowed mutex;
  callers cannot move or destroy it while a guard or waiter borrows it.
  Linux private WAIT/WAKE operations use that address only during the syscall.
  Non-Linux targets use the standard mutex and do not compile these syscalls.
- `server::rpc::InboundRpc::from_rpc` allocates `MaybeUninit<Self>`, then
  writes every field exactly once with an initialized value before
  `assume_init`. Raw writes do not call user code or panic. Feature-gated
  fields must be initialized under the same feature condition as their
  declarations. Adding a field requires updating this initializer.
- `rpc_cancel::RpcCancel` always initializes its `ManuallyDrop<Arc<_>>`.
  Its Drop implementation extracts that Arc exactly once. Recycling requires
  zero remaining sender handles and an Arc strong count of one, so no waiter
  retains the recycled state. Waiters keep their own Arc. Thread-local
  destruction drops an unrecycled Arc rather than leaking it. Each waiting
  future owns its registration until drop. Cancellation and final-sender
  closure wake every registered task, including concurrent upload and response
  tasks. Secondary wakers are removed under a mutex and invoked outside it.
- `lazy_ext::LazyExt` publishes through `OnceLock`; it never mutates an
  exposed map through a shared borrow. Nonempty user context moves into its
  final map, and transport facts are inserted while the request is exclusive.
  Shared lookups do not clone user values. The unpublished empty map stays
  immutable. Mutation requires `&mut self`.
- Static path and authority copies require process-lifetime URI storage.
  Whole cached HTTP requests use ordinary `Clone`, retaining dynamic URI
  allocations. Durable pointer keys retain their original Authority or URI;
  borrowed caller keys require content comparison because addresses can be
  reused. HPACK string caches compare text and allocate process-lifetime
  storage only inside the winning `OnceLock` initializer. Recycling request
  frames drops owned pseudo-header strings even when their field map is stock.
  Queued frames must own their fields or retain an explicit kind that can
  reconstruct them without a thread-local pool. Decoder replay attaches the
  response/trailer map before the frame can move between workers. Stock
  classification validates every required field, not a remembered pointer.
  `HttpStr` owns its allocation when capacity is
  nonzero; otherwise it borrows static or empty bytes. The gRPC prefix helper
  initializes all five bytes before extending the buffer length. Their focused
  Miri tests cover valid inputs; they do not prove every caller invariant.

### Embedded stream slots and outbound owners

- Mutable slab access projects only the bounds-checked selected `Slot` from
  the vector's raw base pointer. Creating a mutable slice over the whole slab
  can invalidate cached pointers to other slots. The projection matches the
  actual enum variant; it does not assume an enum payload offset.
- A cached stream pointer requires a live occupied slot, no slab relocation
  or removal, and valid access permissions. A stable address is insufficient.
  Validate the key before deriving a returned pointer. Reacquire the pointer
  after a callback or helper reborrows that same slot, including transition
  actions, excess-capacity release, padded receives and terminal cleanup.
  A short safe borrow suffices when a closed-state check needs no raw pointer.
- Queued outbound frames detached by reset/error cleanup belong to a caller
  outside both engine guards. Rust drops these outer owners after the guards,
  including during unwinding. Rejected DATA stays in an outer `Option` until
  validation accepts it into the queue. Queue insertion transfers ownership
  before waking the connection. Do not put a replacement owner inside a
  locked closure; its payload destructor could reenter that connection.

The [October 30 readiness record](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/release-readiness-20261030/README.md)
keeps the detecting failures and validation scope for these repairs.

These statements describe required invariants. Focused Miri passes do not
replace independent review, protocol tests or sustained qualification.

---

## 8. PK-12 Arena Prototype (`bench/devloop/cells/arena.rs`, unregistered)

Bench-only prototype behind the PK-12 REJECT decision; not compiled into
any crate (unregistered until SB-08 wires `cells/`). Its small `unsafe`
core has local `// SAFETY:` proofs and Miri strict-provenance coverage
(10/10). Shared invariants, for audit if the prototype is ever revived:

- **Chunk access through `UnsafeCell`.** `BumpArena` owns a chunk list
  behind `UnsafeCell`; all mutation goes through `&self` methods that
  hand out disjoint slices. The arena is `!Sync` (no cross-thread
  sharing), so no aliasing across threads; within a thread, each
  allocation advances a bump cursor and never reuses live bytes.
- **Bump-pointer arithmetic.** `tail.base.add(start)` stays in-bounds:
  `start + len` is checked against the chunk capacity before the
  pointer is formed, and a fresh chunk is allocated otherwise. Chunk
  backing is `u128`-aligned storage (Miri caught an earlier align-1
  `[u8; 16]` backing), so all derived pointers meet payload alignment
  after `align_up`.
- **Capture-once pointers.** Base pointers are captured once in place
  and never re-derived across a `Box` move (Miri/Stacked-Borrows caught
  a repeated-`as_mut_ptr` pop); no pointer outlives its chunk, and
  `reset`/`drop` invalidates all outstanding borrows by lifetime (refs
  borrow the arena).
- **`from_utf8_unchecked_mut`.** Used only on bytes just validated as
  UTF-8 by the probe parser on the same slice, with no intervening
  mutation.

---

## 9. Target Qualification Matrix (PB-07)

The original PB-07 entries use base `fd4500c6` (2026-09-29). The updated i686
rows below describe the [November 2 follow-up](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/readiness-followup-20261102/README.md);
other rows retain their older source pins. A result applies only to its named
checks and recorded revision. Configuring a CI job does not establish a pass
or full production qualification.

| Target / tool | Status | Proof or exclusion |
|---|---|---|
| 64-bit LE host tests (`aarch64`/`x86_64`) | ✅ Qualified | `cargo test -p pbrs --test google_shared --test runtime` and `cargo test -p pbrs --test typed --test depth --test fuzz_parse` pass; `tests/runtime.rs` anchors cover arena adoption, lazy lifetimes, invalidation, LE/endian edges, zeroed primitives. |
| Miri strict provenance, 64-bit LE | ✅ Local proof, CI pending | 2026-09-29 local: lib 74/74 + runtime 26/26 (§6.3). Scheduled proof is the `miri-sanitizers` job in `.github/workflows/compatibility.yml` (weekly + manual dispatch); no same-SHA CI artifact exists yet. |
| ASan/LSan (Linux, `-Zbuild-std`) | Original local check unmeasured | Exact job: `compatibility.yml` → `miri-sanitizers` → step "Run AddressSanitizer and LeakSanitizer" (`RUSTFLAGS="-Zsanitizer=address"`, `cargo test -Zbuild-std`, logs → `compatibility-sanitizer-logs` artifact). The original PB-07 local run used macOS and did not run this Linux check. A configured lane does not establish a pass on the final source. Repro on Linux nightly: `RUSTFLAGS="-Zsanitizer=address" cargo test -p pbrs --lib --target x86_64-unknown-linux-gnu -Zbuild-std`. |
| 32-bit LE execution (`i686-unknown-linux-gnu`) | Local emulation passes; hosted native check pending | The scheduled job detected invalid zeroed defaults at `a3570158`. The follow-up retains the QEMU reproduction and focused repaired checks. The managed runtime rejects native ELF32 execution; QEMU results do not replace `compatibility.yml` → `target-matrix` native execution on the final commit. |
| Big-endian compile (`s390x-unknown-linux-gnu`) | Fresh check pending | Exact job: `compatibility.yml` → `target-matrix` → step "Compile-check big-endian target" (`cargo check -p pbrs --tests --target s390x-unknown-linux-gnu`). This checks that the big-endian branches compile; it does not execute them. Repro: `rustup target add s390x-unknown-linux-gnu && cargo check -p pbrs --target s390x-unknown-linux-gnu`. |
| Big-endian execution | Unmeasured | This follow-up supplies no big-endian execution record. `packed_fixed_matches_big_endian_fallback_algorithm` checks the fallback algorithm explicitly on a little-endian host; it does not establish execution on big-endian hardware or emulation. |
| Miri on i686 | Focused local checks pass | Strict Miri can interpret the i686 layout. The November 2 checks cover explicit zeroed storage, generated defaults and groups; their exact source and compiler are retained. The earlier statement that Miri supported only 64-bit LE was incorrect. |
| Miri on big-endian | Unmeasured | The focused i686 check does not establish big-endian validity or coverage. |
| MSan (`-Zsanitizer=memory`) | ❌ Excluded (Linux-only, uninstrumented deps) | MSan requires fully instrumented std+deps via `-Zbuild-std` on Linux and is not wired into any lane. No claim is made about uninitialized-memory detection beyond Miri. |
| Sustained fuzz (24 CPU-h/major target) | ❌ Unapproved, spend blocked | Recorded in §6.2 only. No campaign has run at this budget; starting one without recorded approval is blocked. |

---

## 10. Open Findings (PB-07)

Items found while qualifying at `fd4500c6`. All four were fixed by the coordinator on 2026-09-29 in the PB-07 follow-up commit (the table records the fix for audit continuity).

| ID | Location | Finding |
|---|---|---|
| PB07-F1 | `src/packed.rs` (fixed_codec `encode`) | FIXED 2026-09-29: `// SAFETY:` rationale added verbatim from §4.2. |
| PB07-F2 | `src/packed.rs` (fixed_codec `encode`) | FIXED 2026-09-29: `packed_byte_len` helper with `checked_mul`, fail-closed panic; unit tests for passthrough and overflow. |
| PB07-F3 | `src/runtime/reflect.rs` (`kernel_fieldkind_to_view`) | The unsafe size-4 fallback was removed on 2026-09-29, but the claim that it was unreachable was incorrect: original generated enum-map views depended on it. QG-05 restores those views through an explicit typed enum codec without restoring size-based inference; see [recovery evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/shared-map-recovery.md). |
| PB07-F4 | `src/lazy.rs` (`Wire::from_slice`/`window`) | FIXED 2026-09-29: `u32_offset` helper with `checked_add` + `u32::try_from`, fail-closed panic; boundary unit tests. |

Resolved in PB-05/PB-06 (kept for audit continuity): wire `usize` overflow, codegen char-boundary slice, JSON duration truncate, timestamp day-0/month-13 arithmetic, text map-default `value:0` — see §6.2 history. No unresolved fuzz crashers remain: no `crash-*` files exist under `fuzz/corpus/` (seeds only), and the minimized findings are embedded as constants in `tests/fuzz_parse.rs`, which passes (1 test feeding 5 corpus inputs).

---

## 11. SIMD Varint Kernels (PK-04)

`src/wire.rs::cont_mask16` classifies a 16-byte varint run into a
continuation-bit mask (bit `i` set iff `chunk[i] >= 0x80`). The unsafe
blocks for each target are confined to that classifier. The validation and decoding
loops use safe, bounds-checked slices. `validate_mixed_runs` assembles
four consecutive 16-byte masks into a `u64` with the first byte at bit
zero on every target. This adds no new unsafe operations. Generated
parsers and the table engine share the classifier through
`validate_varints` and `PackedCodec::decode`.

### 11.1 Unsafe sites and preconditions

- **NEON (`aarch64`).** `vld1q_u8(chunk.as_ptr())` reads exactly the 16
  bytes behind the `&[u8; 16]` shared reference. Callers obtain the array
  from a complete 16-byte chunk or one of four exact slices of a 64-byte
  window. `vld1q` accepts unaligned packet offsets. The comparison, mask
  and horizontal sums operate on register values only. The `transmute` materializes a 16-byte array
  constant as `uint8x16_t` (same size/alignment; every bit pattern is a
  valid vector).
- **SSE2 (`x86_64`).** `_mm_loadu_si128` reads exactly the 16 referenced
  bytes (explicitly unaligned-safe, no over-read);
  `_mm_movemask_epi8` packs register sign bits. No alignment, aliasing, or
  lifetime precondition beyond the shared reference.
- **No target-feature gating.** SSE2 is part of the x86-64 baseline and
  ASIMD of aarch64, so both paths are compile-gated with no runtime
  detection to get wrong. All other targets (32-bit, big-endian) compile
  the scalar byte loop in the same function with identical results.

In all three cases the `unsafe` block cannot cause UB: reads stay inside a
live shared borrow, no raw pointer escapes, and no `set_len`/`from_raw_parts`
is involved.

### 11.2 Classification soundness (safe code, shared by all targets)

- **Validation** starts each outer iteration at a value boundary. When
  `mask & 0x8080 == 0`, bytes 8 and 16 terminate values. No value can
  cross either boundary, so every value finishes within eight bytes.
  When the first nine bytes all continue, byte 10 must be 0 or 1.
  Both terminate the value, including an overlong representation.
  A larger byte signals overflow, including any tenth continuation.
- After a valid ten-byte value the loop can consume more groups of ten
  bytes that end in 0 or 1. Each group starts on a value boundary. If
  any of the first nine bytes terminates a value, every value in the
  group fits in nine bytes or fewer. Otherwise the last byte satisfies
  the ten-byte range check. A larger last byte may be a valid shorter
  value, so restart ordinary validation at the beginning of that group.
- **Long mixed runs** use 64-byte windows with a stride of 55. In the
  first window, bits 9 through 63 cover every possible tenth byte.
  Each subsequent window overlaps nine bytes, so its first candidate
  is the byte immediately after the previous window. The intermediate
  windows need no assumption about the first value's starting position.
  Bit `i` of `tenths` is set when all nine preceding bytes continue.
  The loop checks every such byte for a value of 0 or 1. A longer run
  of continuations would fail that check at its tenth byte. At most
  nine unfinished bytes remain at the end of the final window. Backing
  up by exactly that count returns to a value boundary for the tail.
- For shorter runs, eight leading continuations followed by a clear bit
  consume nine bytes. Otherwise a terminator exists in the low eight bytes.
  Any nine consecutive set bits within 16 must cross positions 7 and 8.
  The last terminator in the low byte therefore locates the only possible
  start of a ten-byte value that ends in this window. Check its tenth
  byte if the preceding nine all continue. At offset 7 the tenth byte
  is in the next window, so leave the whole unfinished value for later.
  The highest set bit of the inverted 16-bit mask marks the last complete
  value. Advancing through that byte preserves the boundary invariant.
- **Decoding** recognizes `mask == 0` as sixteen single-byte values
  and `mask == 0x5555` as eight two-byte values. For other masks,
  `trailing_zeros` counts up to 15 leading single-byte values.
  When there are none, bit 0 is set. A first clear bit at position
  1, 2 or 3 identifies a complete two-, three- or four-byte value.
  Nine leading set bits followed by a tenth byte of 0 or 1 identify
  a complete ten-byte value. Otherwise `decode_wide_pair` checks for
  a first terminator by byte nine. A later or absent terminator means
  the tenth byte exceeds 1 and the decoder must report overflow.
- **Wide pairs.** Invert the mask to get the terminator bits. The first
  width check proves that at least one terminator exists, so clearing
  the lowest bit with `ends & (ends - 1)` cannot underflow. Add one to
  the trailing zero count to obtain the second end offset. If no second
  terminator exists the result is 17, outside the window. Consume the
  second value only if it ends inside the window and needs at most nine
  bytes. This leaves tenth-byte checks and partial values for the next
  iteration or scalar tail.
- `packed_payload` reads a little-endian copy of the same 16-byte
  window. To read a second value, shift by at most 72 bits in a
  `u128`. Pack adjacent seven-bit groups into 14, then 28, then 56
  bits and append the ninth byte. The final mask keeps exactly the
  first `7 * width` bits, at most 63. It discards later values and
  continuation bits. For a pair the helper pushes the first converted
  value and returns the second for the caller to convert and push.
- `packed_value<N>` is safe code over the same 16-byte slice. The caller
  establishes the width before the read. The final byte has no
  continuation bit and contributes at most one payload bit at shift 63.
  Earlier groups contribute seven bits each. Conversion to the field
  type happens once, after reconstruction.
- On a fresh vector with over 160 bytes left, the decoder rounds the
  minimum count for a valid run up to a power of two, capped at 128
  elements. This initial reservation can happen before an error on
  direct decode. It never determines the result length. Later growth
  uses normal vector operations and caller-provided capacity is respected.
- Uniform single-byte and two-byte blocks use the scalar fast paths'
  arithmetic (`b as u64`, `(b0 & 0x7f) | (b1 << 7)`). This preserves
  overlong pairs such as `[0x80, 0x00]`.
- **Error precedence.** The validator checks overflow on the current value
  before skipping any later values. Short tails use the scalar check for
  both truncation and overflow. The decoder still reaches the first
  invalid varint at the same offset and emits the same prefix.

### 11.3 Test anchors

- `packed_decode_checks_both_terminators_in_each_window` covers
  adjacent widths and invalid endings across all seven codecs.
  `packed_zigzag_pairs_end_before_at_and_after_the_window` checks
  generated signed getters at second end offsets 15 through 18.
  See the [paired decoder comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-pairs-20261211/README.md).
- `packed_decode_preserves_values_when_leaving_a_wide_run` checks a
  seven-byte and a nine-byte value in one window and the prefix left
  by a later overflow. `packed_wide_int64_handoff_matches_for_borrowed_and_shared_input`
  checks both generated parsers before and after editing the list.
  [Compare the fixtures with C++ and Python](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-wide-payload-20261212/README.md#compatibility).
- `packed_decode_handles_adjacent_wide_values_and_cuts` checks each
  prefix of a mixed-width run against the scalar decoder for all seven
  codecs. It checks errors after valid values with 15 or 16 bytes left.
  `packed_wide_int64_runs_read_and_reserialize_in_order` reads a second
  16-byte run starting with an overlong zero through the generated
  getter and checks canonical serialization. See the
  [wide-read comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-wide-reads-20261211/README.md).
- `packed_uint64_tenth_byte_changes_only_the_top_bit` checks two
  distinct bit patterns across borrowed and shared generated input.
  Only bit 63 differs. Both parsers reject overflow and missing
  terminators. [Compare Prost, C++ and Python results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-ten-byte-20261212/README.md#compatibility).
- `packed_mixed_widths_check_tenth_bytes_after_a_full_block` shifts a
  negative ID across nine offsets in a generated message and checks
  truncation and overflow before reading any field. The mask sweep
  below confirms that every accepted prefix is independently valid.
  `varint_validation_resumes_after_ten_byte_groups` distinguishes a
  nine-byte value followed by 2 from ten bytes ending in overflow.
  See the [mixed-width trials](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-boundaries-20261211/README.md).
- `packed_decode_handles_reservation_boundaries_and_existing_values`
  checks sizes around the reservation thresholds and verifies existing
  storage survives an error with and without prior values.
- `packed_decode_matches_scalar_at_every_width_and_alignment` and
  `packed_decode_preserves_the_prefix_at_every_tenth_byte` compare all
  seven codecs with the scalar reference, including malformed inputs
  at both 15 and 16 bytes remaining. See the
  [full-read results](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-decode-20261211/README.md).
- `varint_validation_matches_scalar_for_every_continuation_mask` checks
  all 65,536 masks with two terminator values and two input lengths.
  `varint_validation_checks_the_tenth_byte_at_unaligned_boundaries`
  covers a second ten-byte value beginning at offset 10.
  `varint_validation_checks_tenths_across_overlapping_windows` compares
  the scalar and bulk validators around the 64- and 119-byte boundaries.
  `packed_varints_check_each_tenth_byte_before_the_first_read` checks
  four different tenth bytes and a truncated field through both public
  entry points. See the
  [packed-field comparison](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/packed-construction-20261211/README.md).
- `simd_cont_mask_matches_scalar` (`src/wire.rs`): the intrinsic mask
  against the scalar loop over 200k deterministic chunks (500 under Miri).
- `simd_chunk_edges_match_reference` (`src/wire.rs`): chunk-boundary
  lengths (15/16/17/31/32/33), all-singles/all-pairs runs, pairs split
  across the 16-byte boundary, overlong runs, and error tails after full
  chunks, each through the full single/decode/tag/validate/codec
  differential.
- `simd_bulk_decode_matches_scalar` (`src/packed.rs`): every bulk shape
  plus a packed_256-shaped payload and truncated variants across four
  codecs.
- `bulk_varint_differential_campaign` (`src/wire.rs`, env-gated count):
  exhaustive 0–2-byte inputs plus (large runs) the exhaustive 3-byte sweep
  and PRNG shapes biased at chunk boundaries, each through the full
  differential of §11.2. 2026-09-29 local run: 1,016,843,009 inputs, no
  divergence (release, macOS arm64).
- `fuzz/fuzz_targets/varint_diff.rs`: the libFuzzer entry now checks
  packed decode status plus full value vectors for all seven varint
  codecs, so the scheduled QG-02 campaign covers the SIMD loops on every
  fuzz host arch (including x86_64 SSE2, which this worktree cannot
  execute: no QEMU runner per PB-07).
- Miri strict provenance covers the NEON block (Miri executes these
  intrinsics with native-identical results, verified by probe); the
  campaign and mask sweep shrink automatically under `cfg!(miri)`.
- The 32-bit/big-endian lanes compile the scalar fallback: same
  classification code, same differentials; execution proof stays with the
  scheduled `target-matrix` CI job (§9 exclusions apply).

---

## 12. Compression benchmark allocator

`bench/devloop/compression/src/allocator.rs` forwards allocation,
reallocation, and deallocation to `std::alloc::System`. Each call preserves
the original pointer, layout, and requested size. Counters use atomics,
do not allocate, and never access the returned memory. Failed allocations
are not counted. The diagnostic runs on one thread; its enabled window
counts requested allocation bytes, including reallocations, rather than RSS
or live heap usage.

Its unit test checks 64-byte alignment, zeroing, contents after reallocation,
and deallocation with the final layout. Run that source as an isolated Miri
library as described in the [benchmark README](../bench/devloop/compression/README.md).
The allocator is used only in the diagnostic executable.

## 13. Benchmark context-switch counters

`rpc-bench/src/resources.rs::context_switches` calls `getrusage(RUSAGE_SELF)`
on 64-bit Linux. It uses the benchmark's existing `#[repr(C)]` `Rusage` and
`Timeval` definitions: Linux `long` and `time_t` are 64-bit on the supported
targets. Every field permits zero initialization. The stack buffer is valid
for the complete call, its pointer does not escape, and fields are read only
after the call returns success. Negative counters fail capture instead of
being cast to large unsigned values. Other targets report unsupported.

The native exited-thread test checks process-wide accounting. The
[response-status evidence](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/grpc-response-status-20261008/README.md)
also records the host C ABI layout check and isolated Miri caller checks.
Miri cannot execute Linux `getrusage`; its direct-call failure is retained.
The mock checks cover the Rust buffer and counter conversion, not the foreign
implementation. This instrumentation is confined to benchmark executables;
it does not add an unsafe operation to the shipping codec or RPC libraries.
