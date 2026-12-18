#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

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
use std::sync::OnceLock;

use super::arena::EMPTY_BYTES;
#[cfg(test)]
use super::arena::{BYTE_BLOCK, MIN_BYTE_RUN};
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

// The discriminant and byte count leave this much room in the slot
// already required by a pointer and 32-bit index.
const INLINE_BYTES: usize = std::mem::size_of::<(usize, u32, u8)>() - 2;

#[derive(Clone, Copy, Debug)]
pub struct InlineBytes {
    len: u8,
    bytes: [u8; INLINE_BYTES],
}

impl InlineBytes {
    fn new(value: &[u8]) -> Self {
        let mut bytes = [0; INLINE_BYTES];
        bytes[..value.len()].copy_from_slice(value);
        Self {
            len: value.len() as u8,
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
    Inline(InlineBytes),
    // An opaque owner identity, never dereferenced. Every lookup
    // checks the owner and index against its containing message or array.
    ByteIndex { owner: usize, index: u32 },
    Msg(*mut MsgData),
    Repeated(*const RawArrayInner),
    Map(*const RawMapInner),
}

impl FieldKind {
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
    pub entries: SharedSlots<(Vec<u8>, FieldKind)>,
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

// Presence lives in the slot. Keep short tables in the message node
// and allocate larger tables once.
const INLINE_FIELDS: usize = 4;

#[derive(Debug, Clone)]
pub enum FieldSlots {
    Inline {
        values: [FieldKind; INLINE_FIELDS],
        len: usize,
    },
    Heap(Vec<FieldKind>),
}

impl From<Vec<FieldKind>> for FieldSlots {
    fn from(values: Vec<FieldKind>) -> Self {
        Self::Heap(values)
    }
}

impl FieldSlots {
    pub(super) fn new(len: usize) -> Self {
        if len <= INLINE_FIELDS {
            Self::Inline {
                values: [FieldKind::Empty; INLINE_FIELDS],
                len,
            }
        } else {
            Self::Heap(vec![FieldKind::Empty; len])
        }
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
            Self::Inline { .. } => {
                let mut values = Vec::with_capacity(size);
                values.extend_from_slice(self);
                values.resize(size, FieldKind::Empty);
                *self = Self::Heap(values);
            }
        }
    }
}

impl Deref for FieldSlots {
    type Target = [FieldKind];

    fn deref(&self) -> &[FieldKind] {
        match self {
            Self::Inline { values, len } => &values[..*len],
            Self::Heap(values) => values,
        }
    }
}

impl DerefMut for FieldSlots {
    fn deref_mut(&mut self) -> &mut [FieldKind] {
        match self {
            Self::Inline { values, len } => &mut values[..*len],
            Self::Heap(values) => values,
        }
    }
}

// Only long singular values need an owner. Index them by field slot,
// so replacements release old values and sparse tables stay sparse.
#[derive(Debug, Default)]
pub enum StringOwners {
    #[default]
    Empty,
    One(u32, Arc<[u8]>),
    Many(BTreeMap<u32, Arc<[u8]>>),
}

impl StringOwners {
    pub fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_, _) => 1,
            Self::Many(values) => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&mut self) {
        *self = Self::Empty;
    }

    fn insert(&mut self, index: u32, value: Arc<[u8]>) -> FieldKind {
        let owner = value.as_ptr().addr();
        match self {
            Self::One(i, first) if *i != index => {
                *self = Self::Many(BTreeMap::from([(*i, Arc::clone(first)), (index, value)]));
            }
            Self::Many(values) => {
                values.insert(index, value);
            }
            _ => *self = Self::One(index, value),
        }
        FieldKind::ByteIndex { owner, index }
    }

    fn remove(&mut self, index: u32) {
        match self {
            Self::One(i, _) if *i == index => self.clear(),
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
    pub(super) fn indexed(&self, owner: usize, index: u32) -> Option<&Arc<[u8]>> {
        let value = match &self.strs {
            StringOwners::One(i, value) if *i == index => value,
            StringOwners::Many(values) => values.get(&index)?,
            _ => return None,
        };
        (value.as_ptr().addr() == owner).then_some(value)
    }

    fn assign(&mut self, index: usize, value: FieldKind) {
        // Long-to-long writes already replaced the owner in insert().
        if matches!(self.slots[index], FieldKind::ByteIndex { .. })
            && !matches!(value, FieldKind::ByteIndex { .. })
        {
            self.strs.remove(index as u32);
        }
        self.slots[index] = value;
    }

    pub(super) fn string_bytes<'a>(&'a self, slot: &'a FieldKind) -> Option<&'a [u8]> {
        match slot {
            FieldKind::ByteIndex { owner, index } => Some(self.indexed(*owner, *index)?),
            _ => slot.string_bytes(),
        }
    }

    pub fn has(&self, index: usize) -> bool {
        self.slots.get(index).is_some_and(FieldKind::is_present)
    }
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
        self.set_slot(index, FieldKind::I32(value));
    }
    pub unsafe fn get_i64_at_index(self, index: u32, default_value: i64) -> i64 {
        match self.slot(index) {
            FieldKind::I64(v) => v,
            FieldKind::U64(v) => v as i64,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_i64_at_index(self, index: u32, value: i64) {
        self.set_slot(index, FieldKind::I64(value));
    }
    pub unsafe fn get_u32_at_index(self, index: u32, default_value: u32) -> u32 {
        match self.slot(index) {
            FieldKind::U32(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u32_at_index(self, index: u32, value: u32) {
        self.set_slot(index, FieldKind::U32(value));
    }
    pub unsafe fn get_u64_at_index(self, index: u32, default_value: u64) -> u64 {
        match self.slot(index) {
            FieldKind::U64(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_u64_at_index(self, index: u32, value: u64) {
        self.set_slot(index, FieldKind::U64(value));
    }
    pub unsafe fn get_bool_at_index(self, index: u32, default_value: bool) -> bool {
        match self.slot(index) {
            FieldKind::Bool(v) => v,
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_bool_at_index(self, index: u32, value: bool) {
        self.set_slot(index, FieldKind::Bool(value));
    }
    pub unsafe fn get_f32_at_index(self, index: u32, default_value: f32) -> f32 {
        match self.slot(index) {
            FieldKind::F32(v) => v,
            FieldKind::U32(v) => f32::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f32_at_index(self, index: u32, value: f32) {
        self.set_slot(index, FieldKind::F32(value));
    }
    pub unsafe fn get_f64_at_index(self, index: u32, default_value: f64) -> f64 {
        match self.slot(index) {
            FieldKind::F64(v) => v,
            FieldKind::U64(v) => f64::from_bits(v),
            _ => default_value,
        }
    }
    pub unsafe fn set_base_field_f64_at_index(self, index: u32, value: f64) {
        self.set_slot(index, FieldKind::F64(value));
    }
    pub unsafe fn get_string_at_index(self, index: u32, default_value: StringView) -> StringView {
        // A view into a short value must refer to the message slot, never
        // a temporary copy of FieldKind.
        let data = self.data();
        data.slots
            .get(index as usize)
            .and_then(|slot| data.string_bytes(slot))
            .map_or(default_value, StringView::from)
    }
    pub unsafe fn set_base_field_string_at_index(self, index: u32, value: StringView) {
        let value = StringValue::from(unsafe { value.as_ref() });
        self.set_slot(index, self.store_string(index, value));
    }

    pub(super) fn store_string(self, index: u32, value: StringValue) -> FieldKind {
        match value {
            StringValue::Short(bytes) if bytes.len == 0 => FieldKind::Bytes(&EMPTY_BYTES),
            StringValue::Short(bytes) => FieldKind::Inline(bytes),
            StringValue::Long(value) => self.data_mut().strs.insert(index, value),
        }
    }

    pub unsafe fn has_field_at_index(self, index: u32) -> bool {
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
            if index < data.slots.len() {
                data.assign(index, value.singular(field));
                return;
            }
        }
        self.set_slot(index as u32, value);
    }

    fn set_slot(self, index: u32, mut value: FieldKind) {
        let data = self.data_mut();
        let i = index as usize;
        if i >= data.slots.len() {
            data.slots.resize(i + 1);
        }
        // SAFETY: the associated table lives at least as long as the message.
        let fields: &[MiniField] = unsafe { data.mt.0.as_ref() }.map_or(&[], |t| &t.fields);
        if let Some(field) = fields.get(i) {
            if field.oneof_group == 0 {
                value = value.singular(field);
            } else if value.is_present() {
                for (j, other) in fields.iter().take(data.slots.len()).enumerate() {
                    if j != i && other.oneof_group == field.oneof_group {
                        data.assign(j, FieldKind::Empty);
                    }
                }
            }
        }
        data.assign(i, value);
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
        if d.slots.len() != s.slots.len() {
            d.slots.resize(s.slots.len());
        }
        // Keep the old buffers alive until every source pointer has been read.
        let old_strings = std::mem::take(&mut d.strs);
        for (i, (slot, &value)) in d.slots.iter_mut().zip(s.slots.iter()).enumerate() {
            *slot = match value {
                FieldKind::Bytes(p) if std::ptr::eq(p, &EMPTY_BYTES) => value,
                FieldKind::Bytes(p) if !p.is_null() => {
                    d.strs.insert(i as u32, Arc::from((*p).as_slice()))
                }
                FieldKind::ByteIndex { owner, index } => s
                    .indexed(owner, index)
                    .map_or(value, |arc| d.strs.insert(i as u32, Arc::clone(arc))),
                FieldKind::Repeated(p) if !p.is_null() => clone_array(&*p, arena),
                FieldKind::Msg(_) | FieldKind::Map(_) => clone_field_kind(value, arena),
                other => other,
            };
        }
        drop(old_strings);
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
        let (arena, raw) = Arena::with_message(T::mini_table());
        let ptr = MessagePtr {
            raw,
            _phantom: PhantomData,
        };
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
    pub fn as_view(&self) -> MessageViewInner<'_, T> {
        MessageViewInner {
            ptr: self.ptr,
            _phantom: PhantomData,
        }
    }
    pub fn into_view(self) -> MessageViewInner<'msg, T> {
        MessageViewInner {
            ptr: self.ptr,
            _phantom: PhantomData,
        }
    }
    pub fn reborrow(&mut self) -> MessageMutInner<'_, T> {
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
                slots: Vec::new().into(),
                strs: Default::default(),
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
    owner: impl FnOnce() -> Option<Rc<ArenaInner>>,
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
            resolved = Arena::from_owner(owner().expect("raw collection outlived its arena"));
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
    fn raw_slot_growth_preserves_presence_and_initializes_gaps() {
        let arena = Arena::new();
        let ptr = MessagePtr::<()> {
            raw: arena.alloc_msg(MiniTablePtr::dangling()),
            _phantom: PhantomData,
        };
        // SAFETY: this raw message has no linked table. Its live arena
        // holds the slots exclusively for this test.
        unsafe {
            ptr.set_base_field_i32_at_index(0, 0);
            ptr.set_base_field_i32_at_index(INLINE_FIELDS as u32, 17);
            assert!(ptr.has_field_at_index(0));
            assert!(!ptr.has_field_at_index(1));
            assert_eq!(ptr.get_i32_at_index(INLINE_FIELDS as u32, 0), 17);
            ptr.clear();
            assert!(ptr.data().slots.iter().all(|slot| !slot.is_present()));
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
            original.set_base_field_string_at_index(0, b"replaced string payload".into());
            original.set_base_field_string_at_index(0, b"live message payload".into());
            assert_eq!(original.data().strs.len(), 1);
            assert!(copy.deep_copy(original, &clone_arena));
            drop(original_arena);
            assert_eq!(copy.data().strs.len(), 1);
            assert!(copy.deep_copy(copy, &clone_arena));
            assert_eq!(
                copy.get_string_at_index(0, StringView::empty()).as_ref(),
                b"live message payload"
            );
        }
    }

    #[test]
    fn singular_owners_follow_clear_replacement_and_oneof_switches() {
        let mut left = string_field(false);
        left.oneof_group = 1;
        let right = MiniField {
            number: 2,
            ..left.clone()
        };
        let other = MiniField {
            number: 3,
            ..string_field(false)
        };
        let table = MiniTable {
            fields: vec![left, right, other],
            is_map: false,
            enforce_utf8: false,
        };
        let arena = Arena::new();
        let ptr = MessagePtr::<()> {
            raw: arena.alloc_msg(MiniTablePtr(&table)),
            _phantom: PhantomData,
        };
        // SAFETY: all setters have exclusive access. Raw views are copied
        // immediately by each setter, before its source is overwritten.
        unsafe {
            for payload in [b"short".as_slice(), b"long string payload"] {
                ptr.set_base_field_string_at_index(0, payload.into());
                let view = ptr.get_string_at_index(0, StringView::empty());
                ptr.set_base_field_string_at_index(0, view);
                assert_eq!(
                    ptr.get_string_at_index(0, StringView::empty()).as_ref(),
                    payload
                );
            }
            assert_eq!(ptr.data().strs.len(), 1);
            ptr.set_base_field_string_at_index(2, b"unrelated string payload".into());
            for i in 0..32u8 {
                ptr.set_base_field_string_at_index(0, (&[i; 64]).into());
                assert_eq!(ptr.data().strs.len(), 2);
            }
            ptr.set_base_field_string_at_index(1, b"new".into());
            assert!(!ptr.has_field_at_index(0));
            assert_eq!(ptr.data().strs.len(), 1);
            ptr.set_base_field_string_at_index(1, b"longer replacement".into());
            ptr.set_base_field_string_at_index(1, b"".into());
            assert!(ptr.has_field_at_index(1));
            assert_eq!(ptr.data().strs.len(), 1);
            assert_eq!(
                ptr.get_string_at_index(2, StringView::empty()).as_ref(),
                b"unrelated string payload"
            );
            ptr.clear_field_at_index(2);
            assert!(ptr.data().strs.is_empty());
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
        assert!(Rc::ptr_eq(&array.owner().unwrap(), &dst.storage()));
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
            assert!(ArrayItems::from_headers(&slots).is_none());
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
            let copy = ArrayItems::from_headers(&slots).unwrap();
            // Earlier nonempty values must not hide an invalid last slot.
            let last = slots.len() - 1;
            for stop in [Bytes(std::ptr::null()), U64(42)] {
                slots[last] = stop;
                assert!(ArrayItems::from_headers(&slots).is_none());
            }
            let start = last / BYTE_BLOCK * BYTE_BLOCK;
            slots[start..].fill(Bytes(&EMPTY_BYTES));
            let empty = ArrayItems::from_headers(&slots).unwrap();
            let empty = empty.untouched().unwrap();
            assert!((start..slots.len()).all(|i| empty.get(i) == Some(b"".as_slice())));

            drop(src);
            let kind = Repeated(dst.alloc_array_storage(copy));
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
        // Vary individual bytes and lengths after many identical pairs.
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
        let copy = clone_field_kind(Repeated(src.alloc_array_with_items(slots)), &dst);
        drop(src);
        let next = Arena::new();
        let kind = clone_field_kind(copy, &next);
        drop(dst);
        let mut encoded = Vec::new();
        encode_slot(&string_field(true), kind, &mut encoded);
        assert_eq!(encoded, expected);
    }

    #[test]
    fn cloning_neighbor_groups_twice_shares_only_the_immutable_payload() {
        use FieldKind::{Bytes, Repeated};
        let src = Arena::new();
        let items = (0..MIN_BYTE_RUN)
            .map(|i| Bytes(src.alloc_bytes(vec![i.div_ceil(2) as u8])))
            .collect::<Vec<_>>();
        let dst = Arena::new();
        let first = clone_field_kind(Repeated(src.alloc_array_with_items(items)), &dst);
        drop(src);
        let next = Arena::new();
        let second = clone_field_kind(first, &next);
        let (Repeated(a), Repeated(b)) = (first, second) else {
            panic!("expected arrays")
        };
        assert_ne!(a, b);
        // SAFETY: the arrays live in dst and next respectively. The second
        // keeps its own reference to the immutable payload after dst drops.
        let left = unsafe { (*a).items.untouched() }.unwrap();
        let right = unsafe { (*b).items.untouched() }.unwrap();
        assert_eq!(left.owner(), right.owner());
        drop(dst);
        for i in 0..MIN_BYTE_RUN {
            assert_eq!(right.get(i), Some([i.div_ceil(2) as u8].as_slice()));
        }
        assert_eq!(right.get(usize::MAX), None);
    }

    #[test]
    #[cfg(not(miri))]
    fn cumulative_payload_width_cannot_wrap_the_byte_index() {
        // A single small allocation can alias more than 4 GiB of logical data.
        let payload = vec![7; 65_536];
        let items = vec![FieldKind::Bytes(&payload); 65_536];
        assert!(ArrayItems::from_headers(&items).is_none());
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
                let src = Arena::new();
                let original = src.alloc_bytes(vec![123]);
                let mut source = vec![fill; 19];
                source[pos] = Bytes(original);
                let raw = src.alloc_array_with_items(source);
                let FieldKind::Repeated(copy) = clone_field_kind(FieldKind::Repeated(raw), &dst)
                else {
                    panic!("expected array")
                };
                drop(src);
                // SAFETY: dst owns the cloned array and every retained payload.
                let copied = unsafe { &(*copy).items };
                for (i, &item) in copied.borrow().iter().enumerate() {
                    match (item, fill) {
                        (FieldKind::ByteIndex { owner, index }, Bytes(_)) => {
                            let expected = if i == pos { &[123][..] } else { &[] };
                            assert_eq!(copied.indexed(owner, index), Some(expected));
                        }
                        (Bytes(p), _) if i == pos => {
                            assert_ne!(p, original);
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
    fn compact_clone_survives_fusion_and_individual_replacement() {
        use crate::runtime::{kernel_repeated_get, kernel_repeated_set};
        use FieldKind::{Bytes, Repeated};

        // Independent headers with identical bytes, followed by aliases.
        let src = Arena::new();
        let mut slots = (0..64)
            .map(|_| Bytes(src.alloc_bytes(b"same".to_vec())))
            .collect::<Vec<_>>();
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
        let run = array.items.untouched().unwrap();
        assert_eq!(run.get(128), Some(b"same".as_slice()));
        assert_eq!(run.get(129), run.get(128));
        assert!(array.strs.borrow().is_empty());
        drop(src);

        let parent = Arena::new();
        // SAFETY: parent owns the transferred pointers for all subsequent uses.
        unsafe { parent.fuse(&dst) };
        drop(dst);
        assert!(Rc::ptr_eq(&array.owner().unwrap(), &parent.storage()));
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
    fn cloned_headers_preserve_distinct_values_between_aliases() {
        use FieldKind::Bytes;
        let copy = {
            let headers = [vec![1, 0], vec![2, 0]];
            let mut source = vec![Bytes(&headers[0]); 72];
            source[63] = Bytes(&headers[1]);
            ArrayItems::from_headers(&source).unwrap()
        };
        let run = copy.untouched().unwrap();
        for i in 0..72 {
            assert_eq!(
                run.get(i),
                Some([if i == 63 { 2 } else { 1 }, 0].as_slice())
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
            // Refer to the same headers after several intervening values.
            for i in 0..count {
                let value = u8::try_from(i + 1).unwrap();
                let slot = Bytes(src.alloc_bytes(vec![value]));
                for pos in [79 + i, 151 + i] {
                    slots[pos] = slot;
                    expected[pos] = value;
                }
            }
            let a = clone_field_kind(Repeated(src.alloc_array_with_items(slots)), &first);
            drop(src);
            let Repeated(raw) = clone_field_kind(a, &second) else {
                panic!("expected array")
            };
            drop(first);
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
