#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::internal::{Private, SealedInternal};
use crate::message::{Clear, CopyFrom};
use crate::proxied::{AsView, View};
use crate::string::ProtoStr;
use crate::wire::UnknownFields;
use std::cell::{Cell, RefCell};
use std::fmt::Debug;
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::slice;
use std::sync::{Arc, OnceLock};

use super::arena::{BYTE_BLOCK, BYTE_SAMPLE, ByteRun, EMPTY_BYTES, MIN_BYTE_RUN};
use super::slots::SharedSlots;
use super::{
    Arena, ArenaInner, AssociatedMiniTable, MiniField, MiniTablePtr, UpbGetArena, UpbGetMessagePtr,
    UpbGetMessagePtrMut,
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

#[derive(Clone, Copy, Debug)]
pub enum FieldKind {
    Empty,
    I32(i32),
    I64(i64),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Bytes(*const Vec<u8>),
    Msg(*mut MsgData),
    Repeated(*const RawArrayInner),
    Map(*const RawMapInner),
}

impl FieldKind {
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
    pub items: SharedSlots<FieldKind>,
    pub strs: RefCell<Vec<Box<Vec<u8>>>>,
    // Parsed headers stay immutable. Edits replace slots with entries in
    // strs, leaving every other copy and its backing allocation intact.
    pub(super) parsed_bytes: Option<Arc<ByteRun>>,
    pub(crate) owner: Cell<Weak<RefCell<ArenaInner>>>,
}

impl RawArrayInner {
    // Fusion updates only the weak owner, never an entire pinned array.
    // Restore it before calling any child adoption or fusion code.
    pub(super) fn owner(&self) -> Option<Rc<RefCell<ArenaInner>>> {
        let owner = self.owner.take();
        let inner = owner.upgrade();
        self.owner.set(owner);
        inner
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

#[derive(Debug)]
pub struct RawMapInner {
    pub entries: SharedSlots<(Vec<u8>, FieldKind)>,
    pub strs: RefCell<Vec<Box<Vec<u8>>>>,
    pub(crate) owner: Weak<RefCell<ArenaInner>>,
}

#[derive(Debug)]
pub struct MsgData {
    pub slots: Vec<FieldKind>,
    pub has: Vec<bool>,
    #[allow(
        clippy::vec_box,
        reason = "FieldKind::Bytes holds pointers to these Vec headers across growth"
    )]
    pub strs: Vec<Box<Vec<u8>>>,
    pub unknown: UnknownFields,
    pub mt: MiniTablePtr,
}

#[repr(C)]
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
    pub fn raw(&self) -> RawMessage {
        NonNull::new(self.raw).expect("message ptr")
    }

    pub unsafe fn wrap(raw: RawMessage) -> Self {
        Self {
            raw: raw.as_ptr(),
            _phantom: PhantomData,
        }
    }

    pub(crate) fn data(&self) -> &MsgData {
        unsafe { &*self.raw }
    }

    #[expect(
        clippy::mut_from_ref,
        reason = "MessagePtr::as_mut matches the 4.35.1-release kernel ABI"
    )]
    pub(crate) fn data_mut(&self) -> &mut MsgData {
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
        let d = self.data_mut();
        d.slots.fill(FieldKind::Empty);
        d.has.fill(false);
        d.strs.clear();
        d.unknown.clear();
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
            if d.has.get(oneof_index as usize).copied().unwrap_or(false) {
                return mt
                    .fields
                    .get(oneof_index as usize)
                    .map(|f| f.number)
                    .unwrap_or(0);
            }
            return 0;
        }
        for (i, f) in mt.fields.iter().enumerate() {
            if f.oneof_group == group && d.has.get(i).copied().unwrap_or(false) {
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
        self.set_slot(index, FieldKind::I32(value), true);
    }
    pub unsafe fn get_i64_at_index(self, index: u32, default_value: i64) -> i64 {
        match self.slot(index) {
            FieldKind::I64(v) => v,
            FieldKind::U64(v) => v as i64,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_i64_at_index(self, index: u32, value: i64) {
        self.set_slot(index, FieldKind::I64(value), true);
    }
    pub unsafe fn get_u32_at_index(self, index: u32, default_value: u32) -> u32 {
        match self.slot(index) {
            FieldKind::U32(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u32_at_index(self, index: u32, value: u32) {
        self.set_slot(index, FieldKind::U32(value), true);
    }
    pub unsafe fn get_u64_at_index(self, index: u32, default_value: u64) -> u64 {
        match self.slot(index) {
            FieldKind::U64(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u64_at_index(self, index: u32, value: u64) {
        self.set_slot(index, FieldKind::U64(value), true);
    }
    pub unsafe fn get_bool_at_index(self, index: u32, default_value: bool) -> bool {
        match self.slot(index) {
            FieldKind::Bool(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_bool_at_index(self, index: u32, value: bool) {
        self.set_slot(index, FieldKind::Bool(value), true);
    }
    pub unsafe fn get_f32_at_index(self, index: u32, default_value: f32) -> f32 {
        match self.slot(index) {
            FieldKind::F32(v) => v,
            FieldKind::U32(v) => f32::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f32_at_index(self, index: u32, value: f32) {
        self.set_slot(index, FieldKind::F32(value), true);
    }
    pub unsafe fn get_f64_at_index(self, index: u32, default_value: f64) -> f64 {
        match self.slot(index) {
            FieldKind::F64(v) => v,
            FieldKind::U64(v) => f64::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f64_at_index(self, index: u32, value: f64) {
        self.set_slot(index, FieldKind::F64(value), true);
    }
    pub unsafe fn get_string_at_index(self, index: u32, default_value: StringView) -> StringView {
        match self.slot(index) {
            FieldKind::Bytes(p) if !p.is_null() => unsafe { (&*p).as_slice().into() },
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_string_at_index(self, index: u32, value: StringView) {
        let bytes = unsafe { value.as_ref() }.to_vec();
        self.set_slot(index, self.store_string(bytes), true);
    }

    pub(super) fn store_string(self, bytes: Vec<u8>) -> FieldKind {
        let d = self.data_mut();
        d.strs.push(Box::new(bytes));
        FieldKind::Bytes(d.strs.last().expect("string was just inserted").as_ref())
    }

    pub unsafe fn has_field_at_index(self, index: u32) -> bool {
        self.data()
            .has
            .get(index as usize)
            .copied()
            .unwrap_or(false)
    }

    pub unsafe fn clear_field_at_index(self, index: u32) {
        self.set_slot(index, FieldKind::Empty, false);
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
        self.set_slot(index, FieldKind::Msg(value.raw), true);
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
        self.set_slot(index, FieldKind::Repeated(value), true);
    }

    #[inline]
    pub unsafe fn get_or_create_mutable_array_at_index(
        self,
        index: u32,
        arena: &Arena,
    ) -> Option<RawRepeatedField> {
        if let Some(p) = unsafe { self.get_array_at_index(index) } {
            return Some(p);
        }
        Some(self.init_array_at_index(index, arena))
    }

    // Keep first allocation out of the generated accessor's populated path.
    #[inline(never)]
    fn init_array_at_index(self, index: u32, arena: &Arena) -> RawRepeatedField {
        let p = arena.alloc_array();
        self.set_slot(index, FieldKind::Repeated(p), true);
        p
    }

    pub unsafe fn get_map_at_index(self, index: u32) -> Option<RawMap> {
        match self.slot(index) {
            FieldKind::Map(p) if !p.is_null() => Some(p),
            _ => None,
        }
    }

    pub unsafe fn set_map_at_index(self, index: u32, value: RawMap) {
        self.set_slot(index, FieldKind::Map(value), true);
    }

    pub unsafe fn get_or_create_mutable_map_at_index(
        self,
        index: u32,
        arena: &Arena,
    ) -> Option<RawMap> {
        if let Some(p) = unsafe { self.get_map_at_index(index) } {
            return Some(p);
        }
        let p = arena.alloc_map();
        unsafe { self.set_map_at_index(index, p) };
        Some(p)
    }

    pub(crate) fn slot(self, index: u32) -> FieldKind {
        self.data()
            .slots
            .get(index as usize)
            .copied()
            .unwrap_or(FieldKind::Empty)
    }

    /// The wire decoder has already resolved the field and its presence rules.
    pub(crate) fn set_decoded_slot(self, index: usize, field: &MiniField, value: FieldKind) {
        if field.oneof_group == 0 {
            let data = self.data_mut();
            if let (Some(slot), Some(has)) = (data.slots.get_mut(index), data.has.get_mut(index)) {
                *slot = value;
                *has = !field.proto3_singular || !value.is_implicit_default();
                return;
            }
        }
        self.set_slot(index as u32, value, true);
    }

    pub(crate) fn set_slot(self, index: u32, v: FieldKind, mut has: bool) {
        let d = self.data_mut();
        let i = index as usize;
        if i >= d.slots.len() {
            d.slots.resize(i + 1, FieldKind::Empty);
            d.has.resize(i + 1, false);
        }
        if has {
            if let Some(mt) = unsafe { d.mt.0.as_ref() } {
                let field = mt.fields.get(i);
                let group = field.map_or(0, |f| f.oneof_group);
                if group != 0 {
                    for (j, f) in mt.fields.iter().enumerate() {
                        if f.oneof_group == group && j != i && j < d.has.len() {
                            d.has[j] = false;
                            d.slots[j] = FieldKind::Empty;
                        }
                    }
                } else if field.is_some_and(|f| f.proto3_singular) {
                    has = !v.is_implicit_default();
                }
            }
        }
        d.slots[i] = v;
        d.has[i] = has;
    }
}

fn clone_array(src: &RawArrayInner, arena: &Arena) -> FieldKind {
    let items = src.items.borrow();
    if let Some(bytes) = &src.parsed_bytes {
        // Merges, replacements and raw edits can all change the slots.
        // Share only if the owner still accounts for every pointer.
        if bytes.matches(&items) {
            return FieldKind::Repeated(
                arena.alloc_array_storage(items.clone(), Some(bytes.clone())),
            );
        }
    }
    FieldKind::Repeated(arena.alloc_array_with_items(clone_array_items(&items, arena)))
}

fn clone_array_items(source: &[FieldKind], arena: &Arena) -> Vec<FieldKind> {
    if let Some(FieldKind::Bytes(first)) = source.first() {
        // Only a run of the static empty header can be copied verbatim.
        if std::ptr::eq(*first, &EMPTY_BYTES)
            && source[1..]
                .iter()
                .all(|v| matches!(v, FieldKind::Bytes(p) if p == first))
        {
            return source.to_vec();
        }
        if source.len() >= BYTE_BLOCK {
            return clone_byte_items(source, arena);
        }
        return source
            .iter()
            .map(|&item| match item {
                FieldKind::Bytes(p) if !p.is_null() => {
                    // SAFETY: the source keeps the header live through the copy.
                    let payload = unsafe { &*p };
                    // An empty value has no owned payload. Mutators replace
                    // the slot, never writing through the shared header.
                    if payload.is_empty() {
                        FieldKind::Bytes(&EMPTY_BYTES)
                    } else {
                        FieldKind::Bytes(arena.alloc_bytes(payload.clone()))
                    }
                }
                _ => clone_field_kind(item, arena),
            })
            .collect();
    }
    // Do not shallow-copy any pointer variants, even in a mixed array.
    let scalar = |item: &FieldKind| {
        matches!(
            item,
            FieldKind::Empty
                | FieldKind::I32(_)
                | FieldKind::I64(_)
                | FieldKind::U32(_)
                | FieldKind::U64(_)
                | FieldKind::F32(_)
                | FieldKind::F64(_)
                | FieldKind::Bool(_)
        )
    };
    // Check eight tags per loop. The tail and every lane must be safe
    // to copy, even if the first element is a scalar.
    let mut groups = source.chunks_exact(8);
    if groups
        .by_ref()
        .all(|group| group.iter().fold(true, |ok, v| ok & scalar(v)))
        && groups.remainder().iter().all(scalar)
    {
        return source.to_vec();
    }
    source.iter().map(|x| clone_field_kind(*x, arena)).collect()
}

// A new label or edit can interrupt a long sequence of aliases. Keep
// the original lookup and learn at most one block of additional pointers.
// Only publish complete copies. A miss beyond the limit resumes normal
// cloning at the first item still missing from the destination.
#[inline(never)]
fn reuse_after_miss(
    tail: &[FieldKind],
    items: &mut Vec<FieldKind>,
    arena: &Arena,
    copied: &[FieldKind],
    known: impl Fn(*const Vec<u8>) -> Option<FieldKind>,
) {
    // A run can end abruptly, including after several adjacent edits.
    // Require the next four blocks to fit before copying new headers.
    let find = |p| {
        copied
            .iter()
            .position(|s| matches!(s, FieldKind::Bytes(q) if *q == p))
    };
    let mut seen = [std::ptr::null(); BYTE_BLOCK];
    let mut count = 0;
    for &slot in &tail[..4 * BYTE_BLOCK] {
        let FieldKind::Bytes(p) = slot else { return };
        // Empty slots share a static header even in sparse, unrelated
        // arrays. Let ordinary blocks copy those runs together.
        if p.is_null() || std::ptr::eq(p, &EMPTY_BYTES) {
            return;
        }
        if known(p).is_some() || seen[..count].contains(&p) || find(p).is_some() {
            continue;
        }
        if count == seen.len() {
            return;
        }
        seen[count] = p;
        count += 1;
    }
    let mut extra = [(std::ptr::null(), FieldKind::Empty); BYTE_BLOCK];
    let mut used = 0;
    for group in tail.chunks_exact(BYTE_BLOCK) {
        let mut block = [FieldKind::Empty; BYTE_BLOCK];
        for (i, &item) in group.iter().enumerate() {
            let FieldKind::Bytes(p) = item else {
                items.extend_from_slice(&block[..i]);
                return;
            };
            if p.is_null() {
                items.extend_from_slice(&block[..i]);
                return;
            }
            if let Some(slot) = known(p) {
                block[i] = slot;
            } else if let Some((_, slot)) = extra[..used].iter().find(|(q, _)| p == *q) {
                block[i] = *slot;
            } else if let Some(index) = find(p) {
                block[i] = items[index];
            } else {
                if used == extra.len() {
                    items.extend_from_slice(&block[..i]);
                    return;
                }
                let slot = if std::ptr::eq(p, &EMPTY_BYTES) {
                    FieldKind::Bytes(&EMPTY_BYTES)
                } else {
                    clone_field_kind(item, arena)
                };
                extra[used] = (p, slot);
                used += 1;
                block[i] = slot;
            }
        }
        items.extend_from_slice(&block);
    }
}

// A long parsed run may refer to the same immutable headers more than
// once. Map only exact source pointer matches to their already copied
// destination slots. No pointer from the original array is retained.
#[inline(never)]
fn reuse_cloned_bytes(source: &[FieldKind], items: &mut Vec<FieldKind>, arena: &Arena) {
    let (copied, tail) = source.split_at(items.len());
    // The address only selects a bucket. On a collision we can search
    // the sample for the exact pointer or resume ordinary copying.
    // Keep this table (4 KiB on 64-bit) in this nonrecursive helper.
    // A null source can never match an unoccupied entry.
    let key = |p: *const Vec<u8>| p.addr() / std::mem::align_of::<Vec<u8>>() % 256;
    let mut index = [(std::ptr::null(), std::ptr::null()); 256];
    for (&item, &copy) in copied.iter().zip(items.iter()) {
        let (FieldKind::Bytes(p), FieldKind::Bytes(q)) = (item, copy) else {
            return;
        };
        index[key(p)] = (p, q);
    }
    for group in tail.chunks_exact(BYTE_BLOCK) {
        let mut block = [FieldKind::Empty; BYTE_BLOCK];
        for (dst, &item) in block.iter_mut().zip(group) {
            let FieldKind::Bytes(p) = item else { return };
            let (prev, new) = index[key(p)];
            if p.is_null() || p != prev {
                let rest = &source[items.len()..];
                if rest.len() >= 4 * BYTE_BLOCK {
                    reuse_after_miss(rest, items, arena, copied, |p| {
                        let (prev, new) = index[key(p)];
                        (p == prev).then_some(FieldKind::Bytes(new))
                    });
                }
                return;
            }
            *dst = FieldKind::Bytes(new);
        }
        items.extend_from_slice(&block);
    }
}

// Use the final slot vector for temporary group boundaries. Each group
// starts with one fresh payload and can span any number of blocks.
#[inline(never)]
fn clone_byte_neighbors(
    source: &[FieldKind],
    arena: &Arena,
    same: impl Fn(&[FieldKind]) -> bool,
    copy: impl Fn(&FieldKind) -> Vec<u8>,
) -> Vec<FieldKind> {
    let mut items = Vec::with_capacity(source.len());
    items.push(FieldKind::Bool(true));
    let mut count = 1;
    for pair in source.windows(2) {
        // A subsequent clone uses a pointer match at the sample boundary
        // to predict a repeating dictionary. An adjacent pair there would
        // select block copies for the entire suffix. Split just this group.
        let start = items.len() == usize::from(BYTE_SAMPLE) || !same(pair);
        count += usize::from(start);
        items.push(FieldKind::Bool(start));
    }
    let mut values = Vec::with_capacity(count);
    for (slot, start) in source.iter().zip(&items) {
        if matches!(start, FieldKind::Bool(true)) {
            values.push(copy(slot));
        }
    }
    arena.with_byte_run(values.into_boxed_slice(), |headers| {
        let mut headers = headers.iter();
        let mut current = FieldKind::Empty;
        for slot in &mut items {
            if matches!(slot, FieldKind::Bool(true)) {
                current = FieldKind::Bytes(headers.next().expect("one header per group"));
            }
            *slot = current;
        }
        items
    })
}

#[inline(never)]
fn clone_byte_run(source: &[FieldKind], arena: &Arena) -> Option<Vec<FieldKind>> {
    let payload = |slot: &FieldKind| {
        let FieldKind::Bytes(p) = *slot else {
            return None;
        };
        // SAFETY: the immutable source holds every non-null header for the copy.
        unsafe { p.as_ref() }
    };
    // Check fixed-size blocks and then the tail before allocating.
    // Mixed tags, nulls and entirely empty blocks need the fallback.
    let check = |block: &[FieldKind]| {
        let mut nonempty = false;
        for slot in block {
            nonempty |= !payload(slot)?.is_empty();
        }
        nonempty.then_some(())
    };
    let mut blocks = source.chunks_exact(BYTE_BLOCK);
    for group in blocks.by_ref() {
        check(group)?;
    }
    if !blocks.remainder().is_empty() {
        check(blocks.remainder())?;
    }
    // Two samples keep a short prefix of repeats from selecting the
    // grouping pass on a mostly distinct run. The samples only choose
    // the strategy. Every shared header requires a full byte match.
    let same = |pair: &[FieldKind]| {
        let left = payload(&pair[0]).expect("checked header");
        !left.is_empty()
            && left.len() <= 32
            && super::decode::same_wire(left, payload(&pair[1]).expect("checked header"))
    };
    let clustered =
        |block: &[FieldKind]| block.windows(2).filter(|pair| same(pair)).nth(2).is_some();
    let middle = source.len() / 2;
    let copy = |slot: &FieldKind| {
        let bytes = payload(slot).expect("checked header");
        // A known length lets the compiler inline a short copy.
        // Each copied group or independent slot owns its own buffer.
        // No source pointer is retained.
        macro_rules! copy_short {
            ($($len:literal),*) => {
                match bytes.len() {
                    $($len => bytes.first_chunk::<$len>().expect("matched length").to_vec(),)*
                    _ => bytes.clone(),
                }
            };
        }
        copy_short!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16)
    };
    if clustered(&source[..BYTE_BLOCK]) && clustered(&source[middle..middle + BYTE_BLOCK]) {
        return Some(clone_byte_neighbors(source, arena, same, copy));
    }
    let values = source.iter().map(copy).collect();
    Some(arena.with_byte_run(values, |headers| {
        headers
            .iter()
            .map(|bytes| FieldKind::Bytes(bytes))
            .collect()
    }))
}

// Each repeated value normally owns a separate allocation for its header.
// Reuse the decoded block layout for a fresh copy, even after the source
// has been edited. Nonempty payloads always belong to the destination arena.
#[inline(never)]
fn clone_byte_items(mut source: &[FieldKind], arena: &Arena) -> Vec<FieldKind> {
    let sample = usize::from(BYTE_SAMPLE);
    // Try the existing lookup when the first tail header is already in
    // the sample. Otherwise a long independent copy can use one run.
    let try_reuse = source.len() >= sample + BYTE_BLOCK
        && matches!(source[sample], FieldKind::Bytes(next)
            if source[..sample].iter().any(|v| matches!(v, FieldKind::Bytes(p) if *p == next)));
    if !try_reuse && source.len() >= MIN_BYTE_RUN {
        if let Some(items) = clone_byte_run(source, arena) {
            return items;
        }
    }
    let original = source;
    let mut items = Vec::with_capacity(source.len());
    'blocks: while let Some((group, rest)) = source.split_first_chunk::<BYTE_BLOCK>() {
        let mut values: [&[u8]; BYTE_BLOCK] = [&[]; BYTE_BLOCK];
        for (slot, value) in group.iter().zip(&mut values) {
            let FieldKind::Bytes(p) = *slot else {
                break 'blocks;
            };
            // SAFETY: each header is static or held by the live source
            // collection or its arena for the duration of the copy.
            let Some(bytes) = (unsafe { p.as_ref() }) else {
                break 'blocks;
            };
            *value = bytes;
        }
        source = rest;
        if values.iter().all(|v| v.is_empty()) {
            items.extend([FieldKind::Bytes(&EMPTY_BYTES); BYTE_BLOCK]);
            continue;
        }
        arena.append_byte_block(values, &mut items);
        if try_reuse && items.len() == sample {
            reuse_cloned_bytes(original, &mut items, arena);
            source = &original[items.len()..];
        }
    }
    items.extend(source.iter().map(|item| clone_field_kind(*item, arena)));
    items
}

fn clone_field_kind(fk: FieldKind, arena: &Arena) -> FieldKind {
    match fk {
        FieldKind::Bytes(p) if !p.is_null() => unsafe {
            // SAFETY: p belongs to the live source field while this copy is made.
            FieldKind::Bytes(arena.alloc_bytes((*p).clone()))
        },
        FieldKind::Msg(p) if !p.is_null() => FieldKind::Msg(kernel_clone_msg(p, arena)),
        FieldKind::Repeated(p) if !p.is_null() => {
            // SAFETY: the source array stays live through the deep copy.
            unsafe { clone_array(&*p, arena) }
        }
        FieldKind::Map(p) if !p.is_null() => {
            let np = arena.alloc_map();
            unsafe {
                let entries = (*p)
                    .entries
                    .borrow()
                    .iter()
                    .map(|(k, v)| (k.clone(), clone_field_kind(*v, arena)))
                    .collect();
                *(*np).entries.borrow_mut() = entries;
            }
            FieldKind::Map(np)
        }
        other => other,
    }
}

fn copy_msg(dst: *mut MsgData, src: *mut MsgData, arena: &Arena) {
    if dst == src {
        return;
    }
    unsafe {
        let s = &*src;
        let d = &mut *dst;
        d.unknown = s.unknown.clone();
        // An absent generated child exposes a shared empty view with no
        // MiniTable or field slots. The destination already has its type's
        // table and must still be writable after copying this default value.
        if s.slots.is_empty() {
            d.slots.fill(FieldKind::Empty);
            d.has.fill(false);
            d.strs.clear();
            return;
        }
        d.has.clone_from(&s.has);
        d.slots.clone_from(&s.slots);
        // Copy each live string slot once. The source owner list can also
        // contain bytes from earlier assignments. Keep the destination's
        // old buffers alive until every source pointer has been read.
        let old_strings = d.strs.len();
        for slot in &mut d.slots {
            match *slot {
                FieldKind::Bytes(p) if !p.is_null() => {
                    d.strs.push(Box::new((*p).clone()));
                    *slot =
                        FieldKind::Bytes(d.strs.last().expect("string was just copied").as_ref());
                }
                FieldKind::Msg(p) if !p.is_null() => {
                    let child = arena.alloc_msg((*p).mt);
                    copy_msg(child, p, arena);
                    *slot = FieldKind::Msg(child);
                }
                FieldKind::Repeated(p) if !p.is_null() => {
                    *slot = clone_array(&*p, arena);
                }
                FieldKind::Map(p) if !p.is_null() => {
                    *slot = clone_field_kind(FieldKind::Map(p), arena);
                }
                _ => {}
            }
        }
        if old_strings != 0 {
            d.strs.drain(..old_strings);
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct OwnedMessageInner<T> {
    ptr: MessagePtr<T>,
    arena: Arena,
}

impl<T: AssociatedMiniTable> Default for OwnedMessageInner<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: AssociatedMiniTable> OwnedMessageInner<T> {
    pub fn new() -> Self {
        let arena = Arena::new();
        let ptr = MessagePtr::new(&arena).expect("alloc");
        Self { ptr, arena }
    }

    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr.raw()
    }
    pub fn arena(&mut self) -> &Arena {
        &self.arena
    }
}

/// A child prepared by the generated mutable accessor. A general
/// [`MessagePtr`] may be shared or no longer live.
#[repr(transparent)]
pub struct ChildMutPtr<T>(MessagePtr<T>);

#[repr(C)]
#[derive(Debug)]
pub struct MessageMutInner<'msg, T> {
    pub(super) ptr: MessagePtr<T>,
    pub(super) arena: &'msg Arena,
}

impl<'msg, T> MessageMutInner<'msg, T> {
    pub fn mut_of_owned(msg: &'msg mut OwnedMessageInner<T>) -> Self {
        Self {
            ptr: msg.ptr,
            arena: &msg.arena,
        }
    }
    pub fn from_parent<ParentT>(
        parent_msg: MessageMutInner<'msg, ParentT>,
        child: ChildMutPtr<T>,
    ) -> Self {
        Self {
            ptr: child.0,
            arena: parent_msg.arena,
        }
    }

    /// # Safety
    /// `ptr` must point to a live message of type `T` in `arena`. The caller
    /// must have exclusive access to the message for all of `'msg` and must
    /// prevent concurrent mutation of the arena.
    pub unsafe fn wrap(ptr: MessagePtr<T>, arena: &'msg Arena) -> Self {
        Self { ptr, arena }
    }
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr.raw()
    }
    pub fn arena(&self) -> &Arena {
        self.arena
    }
    pub fn as_view(&self) -> MessageViewInner<'msg, T> {
        MessageViewInner {
            ptr: self.ptr,
            _phantom: PhantomData,
        }
    }
    pub fn reborrow<'shorter>(&mut self) -> MessageMutInner<'shorter, T>
    where
        'msg: 'shorter,
    {
        Self {
            ptr: self.ptr,
            arena: self.arena,
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct MessageViewInner<'msg, T> {
    pub(crate) ptr: MessagePtr<T>,
    pub(crate) _phantom: PhantomData<&'msg ()>,
}

impl<T> Copy for MessageViewInner<'_, T> {}
impl<T> Clone for MessageViewInner<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'msg, T> MessageViewInner<'msg, T> {
    pub unsafe fn wrap(ptr: MessagePtr<T>) -> Self {
        Self {
            ptr,
            _phantom: PhantomData,
        }
    }
    pub fn view_of_owned(owned: &'msg OwnedMessageInner<T>) -> Self {
        Self {
            ptr: owned.ptr,
            _phantom: PhantomData,
        }
    }
    pub fn ptr(&self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr.raw()
    }
}

struct EmptyMsg(MsgData);
unsafe impl Sync for EmptyMsg {}
unsafe impl Send for EmptyMsg {}

impl<T: AssociatedMiniTable> Default for MessageViewInner<'static, T> {
    fn default() -> Self {
        static EMPTY: OnceLock<EmptyMsg> = OnceLock::new();
        let raw = EMPTY.get_or_init(|| {
            EmptyMsg(MsgData {
                slots: Vec::new(),
                has: Vec::new(),
                strs: Vec::new(),
                unknown: UnknownFields::default(),
                mt: MiniTablePtr::dangling(),
            })
        });
        MessageViewInner {
            ptr: MessagePtr {
                raw: (&raw.0 as *const MsgData as *mut MsgData),
                _phantom: PhantomData,
            },
            _phantom: PhantomData,
        }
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

/// rust_out owned messages are `{ inner: OwnedMessageInner<T> }` with `ptr` first.
#[repr(C)]
struct OwnedMsgHead {
    raw: *mut MsgData,
    arena: Arena,
}

pub(crate) fn adopt_owned_msg<T>(
    value: T,
    parent: Option<&Arena>,
    owner: impl FnOnce() -> Option<Rc<RefCell<ArenaInner>>>,
) -> FieldKind {
    if std::mem::size_of::<T>() < std::mem::size_of::<OwnedMsgHead>() {
        std::mem::forget(value);
        return FieldKind::Empty;
    }
    let head = unsafe { std::ptr::read(&value as *const T as *const OwnedMsgHead) };
    std::mem::forget(value);
    if head.raw.is_null() {
        return FieldKind::Empty;
    }
    let resolved;
    let parent = match parent {
        Some(parent) => parent,
        None => {
            resolved = Arena {
                inner: owner().expect("raw collection outlived its arena"),
            };
            &resolved
        }
    };
    // SAFETY: value was consumed and the only surviving pointer is the
    // field published into the destination collection below.
    unsafe { parent.fuse(&head.arena) };
    FieldKind::Msg(head.raw)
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
    Self: CopyFrom
        + crate::proxied::AsMut<MutProxied = <Self as crate::proxied::AsView>::Proxied>
        + UpbGetMessagePtrMut,
    <Self as crate::proxied::AsView>::Proxied: crate::proxied::MutProxied,
    for<'a> crate::proxied::Mut<'a, <Self as crate::proxied::AsView>::Proxied>:
        Clear + AsView<Proxied = <Self as crate::proxied::AsView>::Proxied> + UpbGetMessagePtrMut,
{
    fn take_from(&mut self, mut src: impl crate::proxied::AsMut<MutProxied = Self::Proxied>) {
        let mut src = src.as_mut();
        CopyFrom::copy_from(self, AsView::as_view(&src));
        Clear::clear(&mut src);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::encode::encode_slot;
    use crate::runtime::{Arena, FieldType, MiniField, MiniTable, MiniTablePtr, kernel_array_push};
    use crate::string::ProtoString;

    fn string_field(repeated: bool) -> MiniField {
        MiniField {
            number: 1,
            ty: FieldType::String,
            repeated,
            packed: false,
            proto3_singular: false,
            required: false,
            is_map: false,
            sub: MiniTablePtr::dangling(),
            closed_enum: None,
            oneof_group: 0,
        }
    }

    #[test]
    fn copying_a_message_keeps_one_owner_for_each_live_string_slot() {
        let table = MiniTable {
            fields: vec![string_field(false)],
            is_map: false,
            enforce_utf8: false,
        };
        let clone_arena = Arena::new();
        let copy = MessagePtr::<()> {
            raw: clone_arena.alloc_msg(MiniTablePtr(&table)),
            _phantom: PhantomData,
        };
        // SAFETY: both messages and the table stay live during the copy.
        unsafe {
            copy.set_base_field_string_at_index(0, b"old destination".into());
            let original_arena = Arena::new();
            let original = MessagePtr::<()> {
                raw: original_arena.alloc_msg(MiniTablePtr(&table)),
                _phantom: PhantomData,
            };
            original.set_base_field_string_at_index(0, b"replaced".into());
            original.set_base_field_string_at_index(0, b"live".into());
            assert!(copy.deep_copy(original, &clone_arena));
            drop(original_arena);
            assert_eq!(copy.data().strs.len(), 1);
            assert!(copy.deep_copy(copy, &clone_arena));
            assert_eq!(
                copy.get_string_at_index(0, StringView::empty()).as_ref(),
                b"live"
            );
        }
    }

    #[test]
    fn cloned_repeated_strings_are_owned_by_the_new_arena() {
        let original = Arena::new();
        let raw = original.alloc_array();
        kernel_array_push(raw, ProtoString::from("beta"), Some(&original), None);
        let clone = Arena::new();
        let kind = clone_field_kind(FieldKind::Repeated(raw), &clone);
        drop(original);
        let mut encoded = Vec::new();
        encode_slot(&string_field(true), kind, &mut encoded);
        assert_eq!(encoded, [0x0a, 4, b'b', b'e', b't', b'a']);
    }

    fn cloned_items(src: &Arena, dst: &Arena, items: Vec<FieldKind>) -> Vec<FieldKind> {
        let raw = src.alloc_array();
        let len = items.len();
        // SAFETY: the fresh array is exclusively held and src owns all live handles.
        unsafe { *(*raw).items.borrow_mut() = items };
        let FieldKind::Repeated(copy) = clone_field_kind(FieldKind::Repeated(raw), dst) else {
            panic!("expected a cloned array");
        };
        assert_ne!(copy, raw);
        // SAFETY: the destination owns this array and its copied handles.
        let array = unsafe { copy.as_ref() }.unwrap();
        assert!(Rc::ptr_eq(&array.owner().unwrap(), &dst.inner));
        let slots = array.items.borrow();
        assert_eq!(slots.len(), len);
        slots.clone()
    }

    #[test]
    fn long_byte_clones_preserve_null_mixed_and_empty_groups() {
        use FieldKind::{Bytes, U64};

        let data = (0..=MIN_BYTE_RUN)
            .map(|i| vec![i as u8])
            .collect::<Vec<_>>();
        let mut slots = data.iter().map(|s| Bytes(s)).collect::<Vec<_>>();
        let arena = Arena::new();
        let last = MIN_BYTE_RUN;
        for stop in [Bytes(std::ptr::null()), U64(42)] {
            slots[last] = stop;
            assert!(clone_byte_run(&slots, &arena).is_none());
            let copy = clone_array_items(&slots, &arena);
            assert_eq!(copy.len(), slots.len());
            assert!(
                matches!((stop, copy[last]),
                    (Bytes(_), Bytes(p)) if p.is_null()
                ) || matches!((stop, copy[last]), (U64(42), U64(42)))
            );
        }
        slots[last] = Bytes(&data[last]);
        slots[8..16].fill(Bytes(&EMPTY_BYTES));
        assert!(clone_byte_run(&slots, &arena).is_none());
        let copy = clone_array_items(&slots, &arena);
        assert!(
            copy[8..16]
                .iter()
                .all(|s| matches!(s, Bytes(p) if std::ptr::eq(*p, &EMPTY_BYTES)))
        );
        assert!(matches!(copy[last], Bytes(p) if !std::ptr::eq(p, &data[last])));
    }

    #[test]
    fn byte_run_copies_short_widths_and_validates_the_entire_last_block() {
        use FieldKind::{Bytes, Repeated, U64};

        // Exercise every width in complete blocks and in three partial tails.
        for tail in [0..0, 0..6, 6..12, 12..18] {
            let src = Arena::new();
            let dst = Arena::new();
            let mut slots = Vec::new();
            let mut expected = Vec::new();
            for len in (0..=17u8).cycle().take(MIN_BYTE_RUN).chain(tail) {
                slots.push(Bytes(src.alloc_bytes((0..len).collect())));
                expected.extend([10, len]);
                expected.extend(0..len);
            }
            let copy = clone_byte_run(&slots, &dst).unwrap();
            // Earlier nonempty values must not hide an invalid last slot.
            let last = slots.len() - 1;
            for stop in [Bytes(std::ptr::null()), U64(42)] {
                slots[last] = stop;
                assert!(clone_byte_run(&slots, &dst).is_none());
            }
            slots[last / BYTE_BLOCK * BYTE_BLOCK..].fill(Bytes(&EMPTY_BYTES));
            assert!(clone_byte_run(&slots, &dst).is_none());

            drop(src);
            let kind = Repeated(dst.alloc_array_with_items(copy));
            let mut encoded = Vec::new();
            encode_slot(&string_field(true), kind, &mut encoded);
            assert_eq!(encoded, expected);
        }
    }

    #[test]
    fn neighboring_byte_groups_compare_every_byte_and_the_length() {
        use FieldKind::{Bytes, Repeated};

        let src = Arena::new();
        let dst = Arena::new();
        let mut slots = Vec::new();
        let mut expected = Vec::new();
        let mut push = |bytes: &[u8]| {
            slots.push(Bytes(src.alloc_bytes(bytes.to_vec())));
            expected.extend([10, bytes.len() as u8]);
            expected.extend_from_slice(bytes);
        };
        // Select the grouped path at both sample points, then vary
        // individual bytes and final lengths in the trailing groups.
        for i in 0..2 * MIN_BYTE_RUN {
            push(&[((i / 2) % 127) as u8; 8]);
        }
        for len in 0..=17 {
            let mut value = vec![1; len];
            push(&value);
            push(&value);
            for i in 0..len {
                value[i] = 2;
                push(&value);
                value[i] = 1;
                push(&value);
            }
        }
        let copy = clone_byte_run(&slots, &dst).unwrap();
        assert!(matches!((copy[0], copy[1]), (Bytes(p), Bytes(q)) if p == q));
        drop(src);
        let next = Arena::new();
        let again = clone_byte_items(&copy, &next);
        drop(dst);
        let kind = Repeated(next.alloc_array_with_items(again));
        let mut encoded = Vec::new();
        encode_slot(&string_field(true), kind, &mut encoded);
        assert_eq!(encoded, expected);
    }

    #[test]
    fn cloning_neighbor_groups_twice_keeps_the_run_path() {
        use FieldKind::Bytes;

        let sample = usize::from(BYTE_SAMPLE);
        let src = Arena::new();
        let items = (0..MIN_BYTE_RUN)
            .map(|i| Bytes(src.alloc_bytes(vec![i.div_ceil(2) as u8])))
            .collect::<Vec<_>>();
        let dst = Arena::new();
        let first = clone_byte_items(&items, &dst);
        drop(src);
        let next = Arena::new();
        let second = clone_byte_items(&first, &next);
        for copy in [&first, &second] {
            assert!(matches!((copy[sample - 1], copy[sample]), (Bytes(a), Bytes(b)) if a != b));
            assert!(matches!((copy[sample + 1], copy[sample + 2]), (Bytes(a), Bytes(b)) if a == b));
        }
        drop(dst);
        for (i, slot) in second.iter().enumerate() {
            let Bytes(p) = *slot else {
                panic!("expected bytes")
            };
            // SAFETY: next still owns the cloned headers and their buffers.
            assert_eq!(unsafe { &*p }.as_slice(), [i.div_ceil(2) as u8]);
        }
    }

    #[test]
    fn cloned_empty_blocks_share_one_header_across_arenas() {
        let src = Arena::new();
        let first = Arena::new();
        let second = Arena::new();
        let empty = src.alloc_bytes(Vec::new());
        for n in 1..=crate::runtime::arena::BYTE_BLOCK {
            let items = vec![FieldKind::Bytes(empty); n];
            let a = cloned_items(&src, &first, items.clone());
            let b = cloned_items(&src, &second, items);
            let FieldKind::Bytes(header) = a[0] else {
                panic!("expected bytes");
            };
            assert_ne!(header, empty);
            // SAFETY: the first destination remains live.
            assert!(unsafe { header.as_ref() }.unwrap().is_empty());
            for item in a.iter().chain(&b) {
                assert!(matches!(item, FieldKind::Bytes(p) if *p == header));
            }
        }
    }

    #[test]
    fn cloning_an_incomplete_byte_block_preserves_the_whole_suffix() {
        use crate::runtime::arena::BYTE_BLOCK as N;
        use FieldKind::{Bytes, Repeated, U64};

        for stop in [Bytes(std::ptr::null()), U64(u64::MAX)] {
            let src = Arena::new();
            let dst = Arena::new();
            let child = src.alloc_array();
            let payload = |i| if i == 0 { vec![] } else { vec![i as u8] };
            let mut items: Vec<_> = (0..2 * N)
                .map(|i| Bytes(src.alloc_bytes(payload(i))))
                .collect();
            items[N + 2] = stop;
            items.push(Repeated(child));
            let copy = cloned_items(&src, &dst, items);
            assert!(matches!(copy[2 * N], Repeated(p) if p != child && !p.is_null()));
            drop(src);
            for (i, &slot) in copy[..2 * N].iter().enumerate() {
                if i == N + 2 {
                    match stop {
                        Bytes(_) => assert!(matches!(slot, Bytes(p) if p.is_null())),
                        _ => assert!(matches!(slot, U64(u64::MAX))),
                    }
                } else {
                    let Bytes(p) = slot else {
                        panic!("lost slot {i}")
                    };
                    // SAFETY: each header is static or owned by the live dst.
                    assert_eq!(unsafe { p.as_ref() }.unwrap(), &payload(i));
                }
            }
        }
    }

    #[test]
    fn cloned_scalar_slots_preserve_float_bits() {
        use FieldKind::{Empty, F32, F64, I32};
        let nan = 0x7ff8_0000_0000_0042;
        let slots = vec![F32(-0.0), F64(f64::from_bits(nan)), I32(-7), Empty];
        let copy = cloned_items(&Arena::new(), &Arena::new(), slots);
        let [F32(zero), F64(value), I32(-7), Empty] = copy.as_slice() else {
            panic!("unexpected scalar slots");
        };
        assert_eq!(zero.to_bits(), (-0.0f32).to_bits());
        assert_eq!(value.to_bits(), nan);
    }

    #[test]
    fn mixed_scalar_and_static_empty_runs_deep_copy_each_nonempty_slot() {
        use FieldKind::{Bytes, I32};

        for fill in [I32(42), Bytes(&EMPTY_BYTES)] {
            // Exercise every lane, the second group and the tail. A
            // nonempty value anywhere must belong to the new arena.
            for pos in 0..19 {
                let dst = Arena::new();
                let copied = {
                    let src = Arena::new();
                    let original = src.alloc_bytes(vec![123]);
                    let mut source = vec![fill; 19];
                    source[pos] = Bytes(original);
                    let copied = cloned_items(&src, &dst, source);
                    assert!(matches!(copied[pos], Bytes(p) if p != original));
                    copied
                };
                for (i, item) in copied.into_iter().enumerate() {
                    match (item, fill) {
                        (Bytes(p), _) if i == pos => {
                            // SAFETY: dst owns the header after src drops.
                            assert_eq!(unsafe { p.as_ref() }.unwrap(), &[123]);
                        }
                        (I32(42), I32(42)) if i != pos => {}
                        (Bytes(p), Bytes(_)) if i != pos => {
                            // SAFETY: this header is static or owned by dst.
                            assert!(unsafe { p.as_ref() }.unwrap().is_empty());
                        }
                        _ => panic!("wrong clone at {i} after replacing {pos}"),
                    }
                }
            }
        }
    }

    #[test]
    fn shared_clone_headers_survive_fusion_and_individual_replacement() {
        use crate::runtime::{kernel_repeated_get, kernel_repeated_set};
        use FieldKind::{Bytes, Repeated};

        // A parsed constant run has 64 independent headers followed by
        // slots referring to the last matching header in that sample.
        let src = Arena::new();
        let mut slots = Vec::new();
        for _ in 0..8 {
            src.append_byte_block([b"same".as_slice(); 8], &mut slots);
        }
        let Bytes(original) = slots[63] else {
            panic!("expected bytes")
        };
        slots.resize(256, Bytes(original));
        let raw = src.alloc_array_with_items(slots);
        let dst = Arena::new();
        let Repeated(copy) = clone_field_kind(Repeated(raw), &dst) else {
            panic!("expected a cloned array");
        };
        // SAFETY: the live destination owns the new array.
        let array = unsafe { copy.as_ref() }.unwrap();
        let Bytes(cloned) = array.items.borrow()[128] else {
            panic!("expected bytes")
        };
        assert_ne!(cloned, original);
        assert!(matches!(array.items.borrow()[129], Bytes(p) if p == cloned));
        assert!(array.strs.borrow().is_empty());
        drop(src);

        let parent = Arena::new();
        // SAFETY: parent owns the transferred pointers for all subsequent uses.
        unsafe { parent.fuse(&dst) };
        drop(dst);
        assert!(Rc::ptr_eq(&array.owner().unwrap(), &parent.inner));
        // SAFETY: parent owns the array. No view spans either write.
        unsafe {
            for value in ["one", "two"] {
                kernel_repeated_set(copy, 128, ProtoString::from(value), None);
                let get = |i| kernel_repeated_get::<ProtoString>(copy, i, None).unwrap();
                assert_eq!(get(128).as_bytes(), value.as_bytes());
                assert_eq!(get(129).as_bytes(), b"same");
            }
        }
        assert_eq!(array.strs.borrow().len(), 1);
    }

    #[test]
    fn cloned_headers_require_an_exact_match_even_in_the_same_bucket() {
        use FieldKind::Bytes;
        let dst = Arena::new();
        let copy = {
            // Headers 256 elements apart have the same aligned address
            // modulo the bucket count. The last sampled slot wins the bucket.
            let mut headers = vec![Vec::new(); 257];
            headers[0].push(1);
            headers[256].push(2);
            let mut source = vec![Bytes(&headers[0]); 72];
            source[63] = Bytes(&headers[256]);
            clone_array_items(&source, &dst)
        };
        for (i, item) in copy.into_iter().enumerate() {
            let Bytes(p) = item else {
                panic!("lost slot {i}")
            };
            // SAFETY: dst owns each copied header after the source drops.
            assert_eq!(
                unsafe { p.as_ref() }.unwrap(),
                &[if i == 63 { 2 } else { 1 }]
            );
        }
    }

    #[test]
    fn cloned_aliases_resume_after_new_headers_and_survive_a_second_copy() {
        use FieldKind::{Bytes, Repeated};

        for count in [1, BYTE_BLOCK, BYTE_BLOCK + 1] {
            let src = Arena::new();
            let first = Arena::new();
            let second = Arena::new();
            let mut slots = vec![Bytes(src.alloc_bytes(vec![0])); 161];
            let mut expected = vec![0; slots.len()];
            // Break the second lookup block in its last lane, then refer
            // to the same headers after several more blocks of hits.
            for i in 0..count {
                let value = u8::try_from(i + 1).unwrap();
                let slot = Bytes(src.alloc_bytes(vec![value]));
                for pos in [79 + i, 151 + i] {
                    slots[pos] = slot;
                    expected[pos] = value;
                }
            }
            let a = cloned_items(&src, &first, slots);
            drop(src);
            let b = cloned_items(&first, &second, a.clone());
            for i in 0..count {
                let (Bytes(p), Bytes(q)) = (a[79 + i], b[79 + i]) else {
                    panic!("missing copied header");
                };
                assert_ne!(p, q);
                if count <= BYTE_BLOCK {
                    assert!(matches!(a[151 + i], Bytes(r) if r == p));
                    assert!(matches!(b[151 + i], Bytes(r) if r == q));
                }
            }
            drop(first);
            let raw = second.alloc_array_with_items(b);
            let owner = Arena::new();
            // SAFETY: owner owns the transferred pointers for all subsequent uses.
            unsafe { owner.fuse(&second) };
            drop(second);
            let mut encoded = Vec::new();
            encode_slot(&string_field(true), Repeated(raw), &mut encoded);
            let wire = expected.into_iter().flat_map(|v| [10, 1, v]);
            assert!(encoded.into_iter().eq(wire));
        }
    }

    #[test]
    fn cloned_alias_run_stops_before_a_mixed_block() {
        use FieldKind::{Bytes, Repeated};
        let src = Arena::new();
        let dst = Arena::new();
        let value = src.alloc_bytes(vec![1]);
        let child = src.alloc_array();
        let mut items = vec![Bytes(value); 112];
        // One full block after the 64-slot sample, then an in-block miss.
        items[74] = Bytes(std::ptr::null());
        items[75] = Repeated(child);
        items[76] = Bytes(src.alloc_bytes(vec![2]));
        let copy = cloned_items(&src, &dst, items);
        assert!(matches!(copy[74], Bytes(p) if p.is_null()));
        assert!(matches!(copy[75], Repeated(p) if p != child && !p.is_null()));
        drop(src);
        for i in [71, 72, 73, 76, 79] {
            let Bytes(header) = copy[i] else {
                panic!("lost slot {i}")
            };
            // SAFETY: the destination owns every cloned nonempty header.
            assert_eq!(
                unsafe { header.as_ref() }.unwrap(),
                &[if i == 76 { 2 } else { 1 }]
            );
        }
    }
}
