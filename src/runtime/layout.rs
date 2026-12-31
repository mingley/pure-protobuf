#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

mod deferred;
mod owned;
pub use deferred::Deferred;
pub(super) use deferred::{EAGER_CHILD, Edit, resolve};
pub use owned::{ChildMutPtr, MessageMutInner, MessageViewInner, OwnedMessageInner};

use super::byte_run::ArrayItems;
use crate::internal::{Private, SealedInternal};
use crate::message::{Clear, CopyFrom};
use crate::proxied::{AsView, View};
use crate::string::ProtoStr;
use crate::wire::UnknownFields;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::slice;
use std::sync::Arc;

#[cfg(test)]
use super::arena::{BYTE_BLOCK, MIN_BYTE_RUN};
use super::arena::{EMPTY_BYTES, Root};
use super::map::MapStorage;
use super::{
    Arena, ArenaInner, AssociatedMiniTable, MiniField, MiniTable, MiniTablePtr, UpbGetArena,
    UpbGetMessagePtr, UpbGetMessagePtrMut,
};

pub type RawMessage = NonNull<MsgData>;
pub type RawRepeatedField = *const RawArrayInner;
pub type RawMap = *const RawMapInner;
pub type PtrAndLen = StringView;

#[derive(Clone, Copy, Debug)]
pub struct StringView {
    ptr: *const u8,
    len: usize,
}

impl StringView {
    pub const fn empty() -> Self {
        Self {
            ptr: std::ptr::null(),
            len: 0,
        }
    }

    pub unsafe fn as_ref<'a>(self) -> &'a [u8] {
        if self.len == 0 || self.ptr.is_null() {
            &[]
        } else {
            unsafe { slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

impl From<&[u8]> for StringView {
    fn from(s: &[u8]) -> Self {
        Self {
            ptr: s.as_ptr(),
            len: s.len(),
        }
    }
}

impl<const N: usize> From<&[u8; N]> for StringView {
    fn from(s: &[u8; N]) -> Self {
        Self::from(s.as_slice())
    }
}

impl From<&ProtoStr> for StringView {
    fn from(s: &ProtoStr) -> Self {
        Self::from(s.as_bytes())
    }
}

// The discriminant and byte count leave this much room in the slot
// already required by a pointer and 32-bit index.
pub(super) const INLINE_BYTES: usize = std::mem::size_of::<(usize, u32, u8)>() - 2;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct InlineBytes {
    len: u8,
    bytes: [u8; INLINE_BYTES],
}

impl InlineBytes {
    #[inline(always)]
    pub(super) fn new(value: &[u8]) -> Self {
        assert!(value.len() <= INLINE_BYTES);
        Self::from_block(super::short::block(value), value.len())
    }
    /// The first `len` bytes of a block, at most [`INLINE_BYTES`].
    #[inline(always)]
    pub(super) fn from_block(block: u128, len: usize) -> Self {
        let len = len.min(INLINE_BYTES);
        let block = (block & ((1 << (8 * len)) - 1)).to_le_bytes();
        let mut bytes = [0; INLINE_BYTES];
        bytes.copy_from_slice(&block[..INLINE_BYTES]);
        Self {
            len: len as u8,
            bytes,
        }
    }
    pub(super) fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

// Finish borrowing the input before mutating its destination. A raw
// setter can be given a view into the very field it will overwrite.
pub(super) enum StringValue {
    Short(InlineBytes),
    Long(Arc<[u8]>),
}

impl From<&[u8]> for StringValue {
    fn from(bytes: &[u8]) -> Self {
        if bytes.len() <= INLINE_BYTES {
            Self::Short(InlineBytes::new(bytes))
        } else {
            Self::Long(Arc::from(bytes))
        }
    }
}

// `FieldKind::short` depends on this representation.
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum FieldKind {
    Empty = 0,
    I32(i32),
    I64(i64),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Bytes(*const Vec<u8>),
    Inline(InlineBytes) = 9,
    // An opaque owner identity, never dereferenced. Every lookup
    // checks the owner and index against its containing message or array.
    ByteIndex { index: u32, owner: usize },
    Msg(*mut MsgData),
    Repeated(*const RawArrayInner),
    Map(*const RawMapInner),
}

impl FieldKind {
    /// Up to [`INLINE_BYTES`] bytes, assembled in registers. A slot is moved
    /// as one block, and that load has to match one earlier store.
    #[inline(always)]
    pub(super) fn short(value: &[u8]) -> Option<Self> {
        if value.len() > INLINE_BYTES {
            return None;
        }
        let block = super::short::block(value) & ((1 << (8 * value.len())) - 1);
        let word = block << 16 | (value.len() as u128) << 8 | 9;
        const SIZE: usize = std::mem::size_of::<FieldKind>();
        let mut bytes = [0; SIZE];
        bytes.copy_from_slice(&word.to_le_bytes()[..SIZE]);
        // SAFETY: an enum with this representation is laid out like a C
        // struct of its tag and the variant's fields. Here those are bytes,
        // the first of which is a length in range.
        Some(unsafe { std::mem::transmute::<[u8; SIZE], Self>(bytes) })
    }

    #[inline]
    pub(super) fn string_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Inline(value) => Some(value.as_slice()),
            // SAFETY: the caller only reads live slots while their owning
            // message or collection remains borrowed.
            Self::Bytes(raw) => unsafe { raw.as_ref() }.map(Vec::as_slice),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn is_present(&self) -> bool {
        !matches!(self, Self::Empty)
    }

    // Normalize implicit fields at assignment, including wire merges.
    // An explicit default or oneof case keeps its typed slot.
    #[inline]
    fn singular(self, field: &MiniField) -> Self {
        if field.proto3_singular && self.is_implicit_default() {
            Self::Empty
        } else {
            self
        }
    }

    #[inline(always)]
    fn is_implicit_default(self) -> bool {
        match self {
            Self::Empty
            | Self::I32(0)
            | Self::I64(0)
            | Self::U32(0)
            | Self::U64(0)
            | Self::Bool(false) => true,
            // Negative zero is a nondefault wire value.
            Self::F32(value) => value.to_bits() == 0,
            Self::F64(value) => value.to_bits() == 0,
            // SAFETY: the header is static or retained by the message or its
            // arena for the lifetime of the slot.
            Self::Bytes(raw) => unsafe { raw.as_ref() }.is_none_or(Vec::is_empty),
            _ => false,
        }
    }
}

pub struct RawArrayInner {
    pub items: ArrayItems,
    pub strs: RefCell<Vec<Box<Vec<u8>>>>,
    pub(crate) owner: Cell<Weak<ArenaInner>>,
}

// Fusion updates only the weak link on a pinned collection. Restore it
// before calling any child adoption or fusion code.
fn resolve_owner<T>(link: &Cell<Weak<T>>) -> Option<Rc<T>> {
    let owner = link.take();
    let inner = owner.upgrade();
    link.set(owner);
    inner
}

impl RawArrayInner {
    pub(super) fn owner(&self) -> Option<Rc<ArenaInner>> {
        resolve_owner(&self.owner)
    }
}

impl Debug for RawArrayInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawArrayInner")
            .field("items", &self.items)
            .field("strs", &self.strs)
            .finish_non_exhaustive()
    }
}

pub struct RawMapInner {
    pub entries: MapStorage,
    pub strs: RefCell<Vec<Box<Vec<u8>>>>,
    pub(crate) owner: Cell<Weak<ArenaInner>>,
}

impl RawMapInner {
    pub(super) fn owner(&self) -> Option<Rc<ArenaInner>> {
        resolve_owner(&self.owner)
    }
}

impl Debug for RawMapInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawMapInner")
            .field("entries", &self.entries)
            .field("strs", &self.strs)
            .finish_non_exhaustive()
    }
}

// The first four slots can live in the message. Unallocated trailing
// slots have the same meaning as explicit empty slots.
const INLINE_FIELDS: usize = 4;
/// Schemas of up to this size get room for all of their fields at once.
pub(super) const DENSE_FIELDS: usize = 64;
// Reserve a whole schema at once up to this many fields (6 KiB of slots).
const ARENA_FIELDS: usize = 256;

#[derive(Debug)]
pub enum FieldSlots {
    Inline {
        values: [FieldKind; INLINE_FIELDS],
        len: usize,
    },
    Arena(ArenaSlots),
    Heap(Vec<FieldKind>),
    /// A verified frame and a few edits in place of slots.
    Deferred(Deferred),
}

/// Initialized slots in the chunks of the message's own arena. Fusion moves
/// the chunks along with the message, so the address never changes.
#[derive(Debug)]
pub struct ArenaSlots {
    ptr: NonNull<FieldKind>,
    len: usize,
}

impl Clone for FieldSlots {
    fn clone(&self) -> Self {
        match self {
            Self::Inline { values, len } => Self::Inline {
                values: *values,
                len: *len,
            },
            // A copy can outlive the source's arena.
            other => Self::Heap(other.to_vec()),
        }
    }
}

impl From<Vec<FieldKind>> for FieldSlots {
    fn from(values: Vec<FieldKind>) -> Self {
        Self::Heap(values)
    }
}

impl FieldSlots {
    pub(super) fn new(len: usize) -> Self {
        // An absent tail is indistinguishable from empty slots. Keep
        // the first slots inline until a write needs more space.
        Self::Inline {
            values: [FieldKind::Empty; INLINE_FIELDS],
            len: len.min(INLINE_FIELDS),
        }
    }

    // Small and medium messages grow once. Bound speculative
    // initialization for schemas with thousands of fields.
    pub(super) fn grow(&mut self, index: usize, fields: usize) {
        self.resize((index + 1).max(fields.min(64)));
    }

    fn resize(&mut self, size: usize) {
        match self {
            Self::Heap(values) => values.resize(size, FieldKind::Empty),
            Self::Inline { len, values } if size <= INLINE_FIELDS => {
                if size > *len {
                    values[*len..size].fill(FieldKind::Empty);
                }
                *len = size;
            }
            Self::Arena(slots) if size <= slots.len => slots.len = size,
            Self::Inline { .. } | Self::Arena(_) | Self::Deferred(_) => {
                let mut values = Vec::with_capacity(size);
                values.extend_from_slice(self);
                values.resize(size, FieldKind::Empty);
                *self = Self::Heap(values);
            }
        }
    }
}

impl FieldSlots {
    /// Empty slots for a fresh message. `alloc` is as for `reserve_in`.
    #[inline]
    pub(super) fn in_arena(fields: usize, alloc: impl FnOnce(usize) -> NonNull<FieldKind>) -> Self {
        if fields <= INLINE_FIELDS {
            return Self::new(fields);
        }
        let ptr = alloc(fields);
        for i in 0..fields {
            // SAFETY: the fresh allocation has room for every slot.
            unsafe { ptr.add(i).write(FieldKind::Empty) };
        }
        Self::Arena(ArenaSlots { ptr, len: fields })
    }

    /// Move the inline slots into arena storage with room for every field.
    /// Leave small and very wide schemas alone. `alloc` returns
    /// uninitialized room for the given number of slots.
    #[inline]
    pub(super) fn reserve_in(
        &mut self,
        fields: usize,
        alloc: impl FnOnce(usize) -> NonNull<FieldKind>,
    ) {
        if !(INLINE_FIELDS + 1..=ARENA_FIELDS).contains(&fields) {
            return;
        }
        let Self::Inline { values, len } = self else {
            return;
        };
        let ptr = alloc(fields);
        // SAFETY: the fresh allocation has room for `fields` slots. The
        // inline prefix is shorter. Initialize every slot exactly once.
        unsafe {
            ptr.copy_from_nonoverlapping(NonNull::from(&*values).cast(), *len);
            for i in *len..fields {
                ptr.add(i).write(FieldKind::Empty);
            }
        }
        *self = Self::Arena(ArenaSlots { ptr, len: fields });
    }
}

impl Deref for FieldSlots {
    type Target = [FieldKind];

    #[inline]
    fn deref(&self) -> &[FieldKind] {
        match self {
            Self::Inline { values, len } => &values[..*len],
            // SAFETY: all of these slots are initialized. The arena owns
            // both the slots and the message holding this borrow.
            Self::Arena(slots) => unsafe { slice::from_raw_parts(slots.ptr.as_ptr(), slots.len) },
            Self::Heap(values) => values,
            // Kernel code resolves the message first, because its strings
            // and unknown fields live in the tree as well.
            Self::Deferred(frame) => &frame.tree_root().slots,
        }
    }
}

impl DerefMut for FieldSlots {
    #[inline]
    fn deref_mut(&mut self) -> &mut [FieldKind] {
        match self {
            Self::Inline { values, len } => &mut values[..*len],
            // SAFETY: as for a shared borrow. Only this message refers to
            // its slots, and it is borrowed exclusively.
            Self::Arena(slots) => unsafe {
                slice::from_raw_parts_mut(slots.ptr.as_ptr(), slots.len)
            },
            Self::Heap(values) => values,
            Self::Deferred(frame) => &mut frame.tree_root_mut().slots,
        }
    }
}

// Long singular values from one verified message can share a detached
// frame. Eager parsing and subsequent writes own each long value separately.
#[derive(Clone, Debug, Default)]
pub enum StringOwners {
    #[default]
    Empty,
    One(u32, Arc<[u8]>),
    Few(Vec<(u32, Arc<[u8]>)>),
    Many(BTreeMap<u32, Arc<[u8]>>),
    // Initial verified fields share one immutable allocation per message.
    // A later write can own a replacement independently of live windows.
    Shared {
        bytes: Arc<[u8]>,
        live: u32,
        writes: Option<Box<Self>>,
    },
}

// Values keep at most a 1 KiB frame or a frame for which they occupy at
// least a quarter.
#[inline]
pub(super) fn retains_frame(frame: usize, used: usize) -> bool {
    frame <= 1024 || used.saturating_mul(4) >= frame
}

impl StringOwners {
    pub fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_, _) => 1,
            Self::Few(values) => values.len(),
            Self::Many(values) => values.len(),
            Self::Shared { live, writes, .. } => {
                *live as usize + writes.as_deref().map_or(0, Self::len)
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        *self = Self::Empty;
    }

    // The owner identifies the detached frame. The index addresses the
    // canonical LEN prefix. No pointer into the frame is retained.
    pub(super) fn window(
        &mut self,
        bytes: &Arc<[u8]>,
        encoded: &[u8],
        len: usize,
    ) -> Option<FieldKind> {
        // Inline values need no owner.
        if len <= INLINE_BYTES || !retains_frame(bytes.len(), len) {
            return None;
        }
        let owner = bytes.as_ptr().addr();
        let offset = encoded.as_ptr().addr().checked_sub(owner)?;
        bytes.get(offset..)?.get(..encoded.len())?;
        let index = u32::try_from(offset).ok()?;
        match self {
            Self::Shared {
                bytes: source,
                live,
                ..
            } => {
                if !Arc::ptr_eq(bytes, source) {
                    return None;
                }
                *live += 1;
            }
            _ => self.share(bytes, 1),
        }
        Some(FieldKind::ByteIndex { owner, index })
    }

    /// Hold a frame for `live` new windows into it. The owner must not have
    /// a frame yet. Values that were stored before keep their own storage.
    /// The length of the frame that this message came from, if it kept it.
    #[inline]
    pub(super) fn frame_len(&self) -> usize {
        match self {
            Self::Shared { bytes, .. } => bytes.len(),
            _ => 0,
        }
    }

    pub(super) fn share(&mut self, bytes: &Arc<[u8]>, live: u32) {
        debug_assert!(!matches!(self, Self::Shared { .. }));
        let writes = (!self.is_empty()).then(|| Box::new(std::mem::take(self)));
        *self = Self::Shared {
            bytes: Arc::clone(bytes),
            live,
            writes,
        };
    }

    pub(super) fn insert(&mut self, index: u32, value: Arc<[u8]>) -> FieldKind {
        let owner = value.as_ptr().addr();
        const SMALL: usize = 6;
        *self = match std::mem::take(self) {
            Self::One(old, first) if old != index => {
                let mut owners = Vec::with_capacity(SMALL);
                owners.push((old, first));
                owners.push((index, value));
                Self::Few(owners)
            }
            Self::Few(mut values) => {
                if let Some((_, old)) = values.iter_mut().find(|(i, _)| *i == index) {
                    *old = value;
                    Self::Few(values)
                } else if values.len() < SMALL {
                    values.push((index, value));
                    Self::Few(values)
                } else {
                    let mut tree: BTreeMap<_, _> = values.into_iter().collect();
                    tree.insert(index, value);
                    Self::Many(tree)
                }
            }
            Self::Many(mut values) => {
                values.insert(index, value);
                Self::Many(values)
            }
            Self::Empty | Self::One(..) => Self::One(index, value),
            Self::Shared {
                bytes,
                live,
                mut writes,
            } => {
                writes.get_or_insert_default().insert(index, value);
                Self::Shared {
                    bytes,
                    live,
                    writes,
                }
            }
        };
        FieldKind::ByteIndex { owner, index }
    }

    fn remove(&mut self, index: u32, owner: usize, replaced: bool) {
        if let Self::Shared {
            bytes,
            live,
            writes,
        } = self
        {
            if owner == bytes.as_ptr().addr() {
                *live -= 1;
                if *live == 0 {
                    *self = writes.take().map_or(Self::Empty, |values| *values);
                }
            } else if let Some(writes) = writes {
                writes.remove(index, owner, replaced);
            }
            return;
        }
        if replaced {
            return;
        }
        match self {
            Self::One(i, _) if *i == index => self.clear(),
            Self::Few(v) => {
                if let Some(i) = v.iter().position(|(i, _)| *i == index) {
                    v.swap_remove(i);
                }
            }
            Self::Many(values) => {
                values.remove(&index);
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
pub struct MsgData {
    pub slots: FieldSlots,
    pub strs: StringOwners,
    pub unknown: UnknownFields,
    pub mt: MiniTablePtr,
}

impl MsgData {
    fn clear(&mut self) {
        self.reset_deferred();
        self.slots.fill(FieldKind::Empty);
        self.strs.clear();
        self.unknown.clear();
    }

    // Drop a frame along with any tree built from it.
    fn reset_deferred(&mut self) {
        if matches!(self.slots, FieldSlots::Deferred(_)) {
            // SAFETY: the linked table outlives this message.
            let fields = unsafe { self.mt.0.as_ref() }.map_or(0, |t| t.fields.len());
            self.slots = FieldSlots::new(fields);
        }
    }

    pub(super) fn indexed(&self, owner: usize, index: u32) -> Option<&[u8]> {
        let values = match &self.strs {
            StringOwners::Shared { bytes, writes, .. } => {
                if owner == bytes.as_ptr().addr() {
                    let encoded = bytes.get(index as usize..)?;
                    return crate::wire::read_len_bytes(encoded, &mut 0).ok();
                }
                writes.as_deref()?
            }
            other => other,
        };
        let value = match values {
            StringOwners::One(i, value) if *i == index => value,
            StringOwners::Few(v) => &v.iter().find(|(i, _)| *i == index)?.1,
            StringOwners::Many(values) => values.get(&index)?,
            _ => return None,
        };
        (value.as_ptr().addr() == owner).then_some(value)
    }

    #[inline]
    fn assign(&mut self, index: usize, value: FieldKind) {
        self.release(index, matches!(value, FieldKind::ByteIndex { .. }));
        self.slots[index] = value;
    }

    /// Prepare a slot for its next value, which may be another window.
    #[inline]
    fn release(&mut self, index: usize, window: bool) {
        // insert() already replaced an ordinary long value. A window
        // still needs to release its reference to the original frame.
        if let FieldKind::ByteIndex { owner, .. } = self.slots[index] {
            self.strs.remove(index as u32, owner, window);
        }
    }

    #[inline]
    pub(super) fn string_bytes<'a>(&'a self, slot: &'a FieldKind) -> Option<&'a [u8]> {
        match slot {
            FieldKind::ByteIndex { owner, index } => self.indexed(*owner, *index),
            _ => slot.string_bytes(),
        }
    }

    pub fn has(&self, index: usize) -> bool {
        self.slots.get(index).is_some_and(FieldKind::is_present)
    }
}

// Unlike `repr(C)`, this also lets a pair of pointers be returned in
// registers, as every generated `as_mut` does.
#[repr(transparent)]
#[derive(Debug)]
pub struct MessagePtr<T> {
    pub(crate) raw: *mut MsgData,
    pub(crate) _phantom: PhantomData<T>,
}

impl<T> Copy for MessagePtr<T> {}
impl<T> Clone for MessagePtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> MessagePtr<T> {
    #[inline(always)]
    pub(in crate::runtime) fn at(raw: *mut MsgData) -> Self {
        Self {
            raw,
            _phantom: PhantomData,
        }
    }

    pub fn raw(&self) -> RawMessage {
        NonNull::new(self.raw).expect("message ptr")
    }

    pub unsafe fn wrap(raw: RawMessage) -> Self {
        Self {
            raw: raw.as_ptr(),
            _phantom: PhantomData,
        }
    }

    #[inline]
    pub(crate) fn data(&self) -> &MsgData {
        // SAFETY: the pointer designates a live message.
        unsafe { (*self.raw).resolved() }
    }

    #[expect(
        clippy::mut_from_ref,
        reason = "MessagePtr::as_mut matches the 4.35.1-release kernel ABI"
    )]
    pub(crate) fn data_mut(&self) -> &mut MsgData {
        // SAFETY: the caller has exclusive access to a live message, which
        // extends to the tree of a deferred one.
        unsafe { &mut *resolve(self.raw) }
    }

    /// The message itself, which may still be deferred.
    #[inline(always)]
    fn local(&self) -> &MsgData {
        // SAFETY: the pointer designates a live message.
        unsafe { &*self.raw }
    }

    #[inline(always)]
    #[expect(clippy::mut_from_ref, reason = "as for data_mut")]
    fn local_mut(&self) -> &mut MsgData {
        // SAFETY: the caller has exclusive access to a live message.
        unsafe { &mut *self.raw }
    }

    pub fn new(arena: &Arena) -> Option<MessagePtr<T>>
    where
        T: AssociatedMiniTable,
    {
        let raw = arena.alloc_msg(T::mini_table());
        Some(MessagePtr {
            raw,
            _phantom: PhantomData,
        })
    }

    pub unsafe fn clear(self) {
        self.local_mut().clear();
    }

    pub unsafe fn deep_copy(self, src: Self, arena: &Arena) -> bool {
        copy_msg(self.raw, src.raw, arena);
        true
    }

    pub unsafe fn which_oneof_field_number_by_index(self, oneof_index: u32) -> u32 {
        let d = self.data();
        let Some(mt) = (unsafe { d.mt.0.as_ref() }) else {
            return 0;
        };
        let group = mt
            .fields
            .get(oneof_index as usize)
            .map(|f| f.oneof_group)
            .unwrap_or(0);
        if group == 0 {
            if d.has(oneof_index as usize) {
                return mt
                    .fields
                    .get(oneof_index as usize)
                    .map(|f| f.number)
                    .unwrap_or(0);
            }
            return 0;
        }
        for (i, f) in mt.fields.iter().enumerate() {
            if f.oneof_group == group && d.has(i) {
                return f.number;
            }
        }
        0
    }

    pub unsafe fn get_i32_at_index(self, index: u32, default_value: i32) -> i32 {
        match self.slot(index) {
            FieldKind::I32(v) => v,
            FieldKind::U32(v) => v as i32,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_i32_at_index(self, index: u32, value: i32) {
        self.set_with(index, value == 0, || FieldKind::I32(value));
    }
    pub unsafe fn get_i64_at_index(self, index: u32, default_value: i64) -> i64 {
        match self.slot(index) {
            FieldKind::I64(v) => v,
            FieldKind::U64(v) => v as i64,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_i64_at_index(self, index: u32, value: i64) {
        self.set_with(index, value == 0, || FieldKind::I64(value));
    }
    pub unsafe fn get_u32_at_index(self, index: u32, default_value: u32) -> u32 {
        match self.slot(index) {
            FieldKind::U32(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u32_at_index(self, index: u32, value: u32) {
        self.set_with(index, value == 0, || FieldKind::U32(value));
    }
    pub unsafe fn get_u64_at_index(self, index: u32, default_value: u64) -> u64 {
        match self.slot(index) {
            FieldKind::U64(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u64_at_index(self, index: u32, value: u64) {
        self.set_with(index, value == 0, || FieldKind::U64(value));
    }
    pub unsafe fn get_bool_at_index(self, index: u32, default_value: bool) -> bool {
        match self.slot(index) {
            FieldKind::Bool(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_bool_at_index(self, index: u32, value: bool) {
        self.set_with(index, !value, || FieldKind::Bool(value));
    }
    pub unsafe fn get_f32_at_index(self, index: u32, default_value: f32) -> f32 {
        match self.slot(index) {
            FieldKind::F32(v) => v,
            FieldKind::U32(v) => f32::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f32_at_index(self, index: u32, value: f32) {
        self.set_with(index, value.to_bits() == 0, || FieldKind::F32(value));
    }
    pub unsafe fn get_f64_at_index(self, index: u32, default_value: f64) -> f64 {
        match self.slot(index) {
            FieldKind::F64(v) => v,
            FieldKind::U64(v) => f64::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f64_at_index(self, index: u32, value: f64) {
        self.set_with(index, value.to_bits() == 0, || FieldKind::F64(value));
    }
    #[inline(always)]
    pub unsafe fn get_string_at_index(self, index: u32, default_value: StringView) -> StringView {
        // A view into a short value must refer to the message slot, never
        // a temporary copy of FieldKind.
        if let Some(frame) = self.local().deferred() {
            if let Some(value) = frame.bytes(index) {
                return value.map_or(default_value, StringView::from);
            }
        }
        let data = self.data();
        data.slots
            .get(index as usize)
            .and_then(|slot| data.string_bytes(slot))
            .map_or(default_value, StringView::from)
    }
    pub unsafe fn set_base_field_string_at_index(self, index: u32, value: StringView) {
        let bytes = unsafe { value.as_ref() };
        if bytes.len() <= INLINE_BYTES {
            // These are read before the destination changes, as above.
            let short = InlineBytes::new(bytes);
            return if short.len == 0 {
                self.set_with(index, true, || FieldKind::Bytes(&EMPTY_BYTES));
            } else {
                self.set_with(index, false, || FieldKind::Inline(short));
            };
        }
        let value: Arc<[u8]> = Arc::from(bytes);
        if let FieldSlots::Deferred(frame) = &mut self.local_mut().slots {
            if let Some((edit, _)) = frame.entry(index) {
                edit.fill(Edit::Long(value));
                return;
            }
        }
        self.settle_flat();
        self.store_slot(index, self.store_string(index, StringValue::Long(value)));
    }

    pub(super) fn store_string(self, index: u32, value: StringValue) -> FieldKind {
        match value {
            StringValue::Short(bytes) if bytes.len == 0 => FieldKind::Bytes(&EMPTY_BYTES),
            StringValue::Short(bytes) => FieldKind::Inline(bytes),
            StringValue::Long(value) => self.data_mut().strs.insert(index, value),
        }
    }

    pub unsafe fn has_field_at_index(self, index: u32) -> bool {
        if let Some(frame) = self.local().deferred() {
            if let Some(present) = frame.has(index) {
                return present;
            }
        }
        self.data().has(index as usize)
    }

    pub unsafe fn clear_field_at_index(self, index: u32) {
        self.set_slot(index, FieldKind::Empty);
    }

    pub unsafe fn get_message_at_index<ChildT>(self, index: u32) -> Option<MessagePtr<ChildT>> {
        match self.slot(index) {
            FieldKind::Msg(p) if !p.is_null() => Some(MessagePtr {
                raw: p,
                _phantom: PhantomData,
            }),
            _ => None,
        }
    }

    pub unsafe fn set_base_field_message_at_index<ChildT>(
        self,
        index: u32,
        value: MessagePtr<ChildT>,
    ) {
        self.set_slot(index, FieldKind::Msg(value.raw));
    }

    /// # Safety
    /// The message must be exclusively borrowed, owned by `arena`, and have
    /// a child of this type at `index`. Pass the result directly to
    /// [`MessageMutInner::from_parent`] with that same parent.
    pub unsafe fn get_or_create_mutable_message_at_index<ChildT>(
        self,
        index: u32,
        arena: &Arena,
    ) -> Option<ChildMutPtr<ChildT>>
    where
        ChildT: AssociatedMiniTable,
    {
        if let FieldSlots::Deferred(frame) = &mut self.local_mut().slots {
            if let Some(child) = frame.child_mut(index, ChildT::mini_table(), arena) {
                return Some(ChildMutPtr(MessagePtr::at(child)));
            }
        }
        self.settle_for(index, arena);
        if let Some(p) = unsafe { self.get_message_at_index::<ChildT>(index) } {
            return Some(ChildMutPtr(p));
        }
        let child = MessagePtr::<ChildT>::new(arena)?;
        unsafe { self.set_base_field_message_at_index(index, child) };
        Some(ChildMutPtr(child))
    }

    pub unsafe fn get_array_at_index(self, index: u32) -> Option<RawRepeatedField> {
        match self.slot(index) {
            FieldKind::Repeated(p) if !p.is_null() => Some(p),
            _ => None,
        }
    }

    pub unsafe fn set_array_at_index(self, index: u32, value: RawRepeatedField) {
        self.set_slot(index, FieldKind::Repeated(value));
    }

    #[inline]
    pub unsafe fn get_or_create_mutable_array_at_index(
        self,
        index: u32,
        arena: &Arena,
    ) -> Option<RawRepeatedField> {
        self.settle_for(index, arena);
        if let Some(p) = unsafe { self.get_array_at_index(index) } {
            return Some(p);
        }
        Some(self.init_array_at_index(index, arena))
    }

    // Keep first allocation out of the generated accessor's populated path.
    #[inline(never)]
    fn init_array_at_index(self, index: u32, arena: &Arena) -> RawRepeatedField {
        let p = arena.alloc_array();
        self.set_slot(index, FieldKind::Repeated(p));
        p
    }

    pub unsafe fn get_map_at_index(self, index: u32) -> Option<RawMap> {
        match self.slot(index) {
            FieldKind::Map(p) if !p.is_null() => Some(p),
            _ => None,
        }
    }

    pub unsafe fn set_map_at_index(self, index: u32, value: RawMap) {
        self.set_slot(index, FieldKind::Map(value));
    }

    pub unsafe fn get_or_create_mutable_map_at_index(
        self,
        index: u32,
        arena: &Arena,
    ) -> Option<RawMap> {
        self.settle_for(index, arena);
        if let Some(p) = unsafe { self.get_map_at_index(index) } {
            return Some(p);
        }
        let p = arena.alloc_map();
        unsafe { self.set_map_at_index(index, p) };
        Some(p)
    }

    pub(crate) fn slot(self, index: u32) -> FieldKind {
        if let Some(frame) = self.local().deferred() {
            if let Some(value) = frame.peek(index).or_else(|| frame.first(index)) {
                return value;
            }
        }
        self.data()
            .slots
            .get(index as usize)
            .copied()
            .unwrap_or(FieldKind::Empty)
    }

    // The table cached a non-oneof scalar with the expected wire kind.
    #[inline(always)]
    pub(super) fn set_scalar(self, index: usize, implicit: bool, value: FieldKind) {
        let data = self.local_mut();
        if index >= data.slots.len() {
            self.set_slot(index as u32, value);
            return;
        }
        data.assign(
            index,
            if implicit && value.is_implicit_default() {
                FieldKind::Empty
            } else {
                value
            },
        );
    }
    /// The wire decoder has already resolved the field and its presence rules.
    #[inline]
    pub(crate) fn set_decoded_slot(self, index: usize, field: &MiniField, value: FieldKind) {
        if field.oneof_group == 0 {
            let data = self.local_mut();
            if index < data.slots.len() {
                data.assign(index, value.singular(field));
                return;
            }
        }
        self.set_slot(index as u32, value);
    }

    #[inline]
    fn set_slot(self, index: u32, value: FieldKind) {
        if let FieldSlots::Deferred(frame) = &mut self.local_mut().slots {
            if let Some((edit, implicit)) = frame.entry(index) {
                if !(implicit && value.is_implicit_default()) {
                    edit.fill(Edit::Slot(value));
                }
                return;
            }
        }
        self.settle_flat();
        self.store_slot(index, value);
    }

    /// Set a scalar. Create the value where it will stay. Its parts would otherwise be
    /// written to the stack first and then copied together.
    #[inline(always)]
    fn set_with(self, index: u32, default: bool, value: impl Fn() -> FieldKind) {
        if let FieldSlots::Deferred(frame) = &mut self.local_mut().slots {
            if let Some((edit, implicit)) = frame.entry(index) {
                if !(implicit && default) {
                    edit.fill(Edit::Slot(value()));
                }
                return;
            }
        }
        let place = MessagePtr::<()>::at(self.raw).slot_place(index, default);
        if let Some(slot) = place {
            // SAFETY: this exclusive user just got the live, empty slot.
            unsafe { slot.write(value()) };
        }
    }

    /// Set a field of a message that has no value for it or its oneof yet.
    #[inline(always)]
    pub(in crate::runtime) fn set_fresh(self, index: u32, value: FieldKind) {
        let slots = self.local_mut().slots.as_mut_ptr_range();
        // SAFETY: both pointers delimit this message's slots, and the slot
        // is written only inside them.
        unsafe {
            if (index as isize) < slots.end.offset_from(slots.start) {
                slots.start.add(index as usize).write(value);
                return;
            }
        }
        self.set_slot(index, value);
    }

    fn store_slot(self, index: u32, value: FieldKind) {
        if !value.is_present() {
            // Clearing one member of a oneof leaves the others alone.
            let data = self.data_mut();
            if (index as usize) < data.slots.len() {
                data.assign(index as usize, FieldKind::Empty);
            }
            return;
        }
        let window = matches!(value, FieldKind::ByteIndex { .. });
        let default = value.is_implicit_default();
        let place = MessagePtr::<()>::at(self.raw).clear_slot(index, default, window);
        if let Some(slot) = place {
            // SAFETY: as in `set_with`.
            unsafe { slot.write(value) };
        }
    }

    #[inline(never)]
    fn slot_place(self, index: u32, default: bool) -> Option<*mut FieldKind> {
        let data = self.local_mut();
        let i = index as usize;
        // The usual case: a plain field of a message with room for it.
        let slot = match &mut data.slots {
            // SAFETY: the index is in range, and the caller has exclusive
            // access.
            FieldSlots::Arena(slots) if i < slots.len => unsafe { Some(slots.ptr.add(i).as_mut()) },
            FieldSlots::Inline { values, len } if i < *len => values.get_mut(i),
            _ => None,
        };
        // SAFETY: the associated table outlives the message.
        let field = unsafe { data.mt.0.as_ref() }.and_then(|t| t.fields.get(i));
        if let (Some(slot), Some(field)) = (slot, field.filter(|f| f.oneof_group == 0)) {
            if !matches!(slot, FieldKind::ByteIndex { .. }) {
                *slot = FieldKind::Empty;
                return (!(default && field.proto3_singular)).then_some(slot);
            }
        }
        self.settle_flat();
        self.clear_slot(index, default, false)
    }

    /// Clear a slot, and the other members of its oneof if it gets a value.
    /// Return the place for that value, unless the field stores no default.
    #[inline(always)]
    fn clear_slot(self, index: u32, default: bool, window: bool) -> Option<*mut FieldKind> {
        let data = self.data_mut();
        let i = index as usize;
        // SAFETY: the associated table lives at least as long as the message.
        let fields: &[MiniField] = unsafe { data.mt.0.as_ref() }.map_or(&[], |t| &t.fields);
        if i >= data.slots.len() {
            data.slots.grow(i, fields.len());
        }
        let mut skip = false;
        if let Some(field) = fields.get(i) {
            if field.oneof_group == 0 {
                skip = default && field.proto3_singular;
            } else {
                for (j, other) in fields.iter().take(data.slots.len()).enumerate() {
                    if j != i && other.oneof_group == field.oneof_group {
                        data.assign(j, FieldKind::Empty);
                    }
                }
            }
        }
        data.release(i, window && !skip);
        let slot = &mut data.slots[i];
        *slot = FieldKind::Empty;
        (!skip).then_some(slot)
    }
}

fn clone_array(src: &RawArrayInner, arena: &Arena) -> FieldKind {
    let copy = src
        .items
        .clone_with(|items| clone_array_items(items, arena));
    FieldKind::Repeated(arena.alloc_array_storage(copy))
}

#[inline(never)]
fn clone_array_items(source: &[FieldKind], arena: &Arena) -> Vec<FieldKind> {
    // Copy scalar values and indices in bulk. Deep-copy every pointer,
    // including in mixed arrays produced by edits or low-level callers.
    let mut items = source.to_vec();
    for item in &mut items {
        if matches!(
            item,
            FieldKind::Bytes(_) | FieldKind::Msg(_) | FieldKind::Repeated(_) | FieldKind::Map(_)
        ) {
            *item = clone_field_kind(*item, arena);
        }
    }
    items
}

fn clone_field_kind(fk: FieldKind, arena: &Arena) -> FieldKind {
    match fk {
        FieldKind::Bytes(p) if std::ptr::eq(p, &EMPTY_BYTES) => fk,
        FieldKind::Bytes(p) if !p.is_null() => unsafe {
            // SAFETY: p belongs to the live source field while this copy is made.
            if (*p).is_empty() {
                FieldKind::Bytes(&EMPTY_BYTES)
            } else {
                FieldKind::Bytes(arena.alloc_bytes((*p).clone()))
            }
        },
        FieldKind::Msg(p) if !p.is_null() => FieldKind::Msg(kernel_clone_msg(p, arena)),
        FieldKind::Repeated(p) if !p.is_null() => {
            // SAFETY: the source array stays live through the deep copy.
            unsafe { clone_array(&*p, arena) }
        }
        FieldKind::Map(p) if !p.is_null() => {
            // SAFETY: the source map stays live through the deep copy.
            let entries = unsafe { &*p }
                .entries
                .clone_with(|value| clone_field_kind(value, arena));
            FieldKind::Map(arena.alloc_map_storage(entries))
        }
        other => other,
    }
}

fn copy_msg(dst: *mut MsgData, src: *mut MsgData, arena: &Arena) {
    if dst == src {
        return;
    }
    // SAFETY: the caller retains both arena allocations and the linked
    // schema throughout the copy. The destination is exclusively borrowed.
    // Only the unchanged source supplies payload pointers during cloning.
    unsafe {
        if let Some(frame) = (*src).deferred() {
            let slots = FieldSlots::Deferred(frame.copy(arena));
            let d = &mut *dst;
            d.slots = slots;
            d.strs.clear();
            d.unknown.fields.clear();
            return;
        }
        let s = (*src).resolved();
        let d = &mut *dst;
        if matches!(d.slots, FieldSlots::Deferred(_)) {
            d.reset_deferred();
            d.strs.clear();
        }
        if s.unknown.fields.is_empty() {
            d.unknown.fields.clear();
        } else {
            d.unknown = s.unknown.clone();
        }
        // An absent generated child exposes a shared empty view with no
        // MiniTable or field slots. The destination already has its type's
        // table and must still be writable after copying this default value.
        if s.slots.is_empty() {
            d.slots.fill(FieldKind::Empty);
            d.strs.clear();
            return;
        }
        // Keep source pointers private until their owners have been cloned.
        // Reuse the destination's slot buffer and retain its string owners
        // throughout the copy, including recursive copies.
        let mut slots =
            if let (FieldSlots::Inline { .. }, FieldSlots::Inline { .. }) = (&d.slots, &s.slots) {
                s.slots.clone()
            } else {
                arena.reserve_slots(&mut d.slots, s.slots.len());
                let mut slots = std::mem::replace(&mut d.slots, FieldSlots::new(0));
                slots.resize(s.slots.len());
                slots.copy_from_slice(&s.slots);
                slots
            };
        let mut strings = s.strs.clone();
        for (i, slot) in slots.iter_mut().enumerate() {
            match *slot {
                FieldKind::Bytes(p) if !p.is_null() && !std::ptr::eq(p, &EMPTY_BYTES) => {
                    *slot = strings.insert(i as u32, Arc::from((*p).as_slice()));
                }
                FieldKind::Repeated(_) | FieldKind::Msg(_) | FieldKind::Map(_) => {
                    *slot = clone_field_kind(*slot, arena);
                }
                _ => {}
            }
        }
        d.strs = strings;
        d.slots = slots;
    }
}

#[allow(
    clippy::vec_box,
    reason = "FieldKind::Bytes points at Vec headers that must stay put across storage growth"
)]
pub(crate) fn retain_bytes(storage: &RefCell<Vec<Box<Vec<u8>>>>, bytes: Vec<u8>) -> *const Vec<u8> {
    let mut strings = storage.borrow_mut();
    strings.push(Box::new(bytes));
    strings.last().expect("bytes were just inserted").as_ref()
}

#[allow(
    clippy::vec_box,
    reason = "FieldKind::Bytes points at Vec headers owned by these stable boxes"
)]
pub(crate) fn release_bytes(storage: &RefCell<Vec<Box<Vec<u8>>>>, kind: FieldKind) {
    if let FieldKind::Bytes(ptr) = kind {
        let mut strings = storage.borrow_mut();
        if let Some(index) = strings
            .iter()
            .position(|value| std::ptr::eq::<Vec<u8>>(value.as_ref(), ptr))
        {
            strings.swap_remove(index);
        }
    }
}

pub(crate) fn kernel_clone_msg(src: *mut MsgData, arena: &Arena) -> *mut MsgData {
    if src.is_null() {
        return src;
    }
    unsafe {
        let dst = arena.alloc_msg((*src).mt);
        copy_msg(dst, src, arena);
        dst
    }
}

impl<T> Clear for T
where
    Self: SealedInternal + UpbGetMessagePtrMut,
{
    fn clear(&mut self) {
        unsafe { self.get_ptr_mut(Private).clear() }
    }
}

impl<T> CopyFrom for T
where
    Self: SealedInternal + AsView + UpbGetArena + UpbGetMessagePtr,
    Self::Proxied: AssociatedMiniTable,
    for<'a> View<'a, Self::Proxied>: UpbGetMessagePtr,
{
    fn copy_from(&mut self, src: impl AsView<Proxied = Self::Proxied>) {
        let src_ptr = src.as_view().get_ptr(Private);
        let dst = self.get_ptr(Private);
        let arena = self.get_arena(Private);
        copy_msg(dst.raw, src_ptr.raw, arena);
    }
}

impl<T> crate::message::TakeFrom for T
where
    Self: CopyFrom + crate::proxied::AsMut + UpbGetMessagePtrMut,
    for<'a> crate::proxied::Mut<'a, <Self as crate::proxied::AsMut>::MutProxied>:
        Clear + UpbGetMessagePtrMut,
{
    fn take_from(&mut self, mut src: impl crate::proxied::AsMut<MutProxied = Self::Proxied>) {
        let mut src = src.as_mut();
        CopyFrom::copy_from(self, AsView::as_view(&src));
        Clear::clear(&mut src);
    }
}

#[cfg(test)]
mod tests;
