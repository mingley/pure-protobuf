//! The types in generated owners, proxies and views, and the field accessors.
//!
//! An accessor gets the index of its field as a constant. Together with
//! [`AssociatedMiniTable::FIELDS`], which is a constant too, a getter compiles
//! to a test of the presence bit and one load.
//!
//! # Safety
//!
//! [`OwnedMessageInner`] owns a block. A mutable proxy borrows its owner for as
//! long as it lives, and so do the views, so the pointers in them are live and
//! exclusive where they have to be. Generated code upholds what is left: an
//! index belongs to a field of `T` with the type that the accessor names.

use super::{AssociatedMiniTable, MiniTablePtr, RawMap, RawRepeatedField, table};
use crate::kernel::block::{Block, Header};
use crate::kernel::node::{self, List, Node, Slot, Str};
use crate::kernel::owned::{Describe, Owned};
use crate::kernel::parse::Options;
use crate::kernel::table::{Field, Table};
use crate::kernel::{Failure, copy};
use crate::string::ProtoStr;
use std::fmt::{self, Debug};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};

pub type RawMessage = NonNull<Node>;
pub type PtrAndLen = StringView;

/// A string that generated code turns into a slice with its own lifetime.
#[derive(Clone, Copy, Debug)]
pub struct StringView {
    ptr: *const u8,
    len: usize,
}
impl StringView {
    pub const fn empty() -> Self {
        Self {
            ptr: ptr::dangling(),
            len: 0,
        }
    }
    /// # Safety
    /// The string lives for `'a`.
    #[inline(always)]
    pub unsafe fn as_ref<'a>(self) -> &'a [u8] {
        // SAFETY: the pointer comes from a slice.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}
impl From<&[u8]> for StringView {
    #[inline(always)]
    fn from(s: &[u8]) -> Self {
        Self {
            ptr: s.as_ptr(),
            len: s.len(),
        }
    }
}
impl<const N: usize> From<&[u8; N]> for StringView {
    #[inline(always)]
    fn from(s: &[u8; N]) -> Self {
        Self::from(s.as_slice())
    }
}
impl From<&ProtoStr> for StringView {
    #[inline(always)]
    fn from(s: &ProtoStr) -> Self {
        Self::from(s.as_bytes())
    }
}

/// The memory of a message that is being changed. Refers to it, and does not
/// own it. There is no way to make one in safe code.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Arena(Block);
impl Arena {
    #[inline(always)]
    pub(super) fn header(&self) -> *mut Header {
        self.0.as_ptr()
    }
}
impl Debug for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Arena")
    }
}

/// A message and the block that owns it. The block is null when the message is
/// only read.
pub struct MessagePtr<T> {
    pub(super) node: *mut Node,
    pub(super) block: *mut Header,
    of: PhantomData<T>,
}
impl<T> Copy for MessagePtr<T> {}
impl<T> Clone for MessagePtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Debug for MessagePtr<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Pointer::fmt(&self.node, f)
    }
}

/// A child that a mutable accessor returned.
pub struct ChildMutPtr<T>(MessagePtr<T>);

macro_rules! scalars {
    ($($get:ident $set:ident $t:ty;)*) => { $(
        #[inline(always)]
        pub unsafe fn $get(self, index: u32, default: $t) -> $t {
            // SAFETY: see the module.
            unsafe { node::get(self.node, Self::slot(index), default) }
        }
        #[inline(always)]
        pub unsafe fn $set(self, index: u32, value: $t) {
            // SAFETY: see the module.
            unsafe {
                self.select(index);
                node::set(self.node, Self::slot(index), value);
            }
        }
    )* };
}

impl<T> MessagePtr<T> {
    #[inline(always)]
    pub(super) fn new(node: *mut Node, block: *mut Header) -> Self {
        MessagePtr {
            node,
            block,
            of: PhantomData,
        }
    }
    pub fn raw(&self) -> RawMessage {
        // SAFETY: a message is never null.
        unsafe { NonNull::new_unchecked(self.node) }
    }
}

#[allow(
    clippy::missing_safety_doc,
    reason = "the module states the contract of all accessors"
)]
impl<T: AssociatedMiniTable> MessagePtr<T> {
    #[inline(always)]
    pub(super) fn field(index: u32) -> &'static Field {
        &T::FIELDS[index as usize]
    }
    #[inline(always)]
    pub(super) fn slot(index: u32) -> Slot {
        Slot {
            offset: Self::field(index).offset,
            index,
        }
    }
    /// Removes the other members of the field's oneof.
    #[inline(always)]
    unsafe fn select(self, index: u32) {
        // SAFETY: see the module.
        unsafe { node::select(self.block, self.node, Self::field(index), table::<T>()) }
    }

    scalars! {
        get_i32_at_index set_base_field_i32_at_index i32;
        get_i64_at_index set_base_field_i64_at_index i64;
        get_u32_at_index set_base_field_u32_at_index u32;
        get_u64_at_index set_base_field_u64_at_index u64;
        get_bool_at_index set_base_field_bool_at_index bool;
        get_f32_at_index set_base_field_f32_at_index f32;
        get_f64_at_index set_base_field_f64_at_index f64;
    }

    #[inline(always)]
    pub unsafe fn has_field_at_index(self, index: u32) -> bool {
        // SAFETY: see the module.
        unsafe { node::has(self.node, index as usize) }
    }
    #[inline(always)]
    pub unsafe fn clear_field_at_index(self, index: u32) {
        // SAFETY: see the module.
        unsafe {
            let field = Self::field(index);
            if field.kind.is_scalar() && !field.is(Field::REPEATED) {
                node::clear_scalar(self.node, Self::slot(index));
            } else {
                node::clear(self.block, self.node, index as usize, table::<T>());
            }
        }
    }
    /// The number of the member that is set, or 0. `index` is any member.
    #[inline(always)]
    pub unsafe fn which_oneof_field_number_by_index(self, index: u32) -> u32 {
        let field = Self::field(index);
        // SAFETY: see the module.
        unsafe {
            if node::has(self.node, index as usize) {
                return field.number;
            }
            let other = (*self.node).has & field.others;
            if other != 0 {
                return T::FIELDS[other.trailing_zeros() as usize].number;
            }
            for &(i, bits) in field.others_wide {
                let other = *node::word(self.node, i as usize) & bits;
                if other != 0 {
                    let index = 63 + i as usize * 64 + other.trailing_zeros() as usize;
                    return T::FIELDS[index].number;
                }
            }
            0
        }
    }

    #[inline(always)]
    pub unsafe fn get_string_at_index(self, index: u32, default: StringView) -> StringView {
        // SAFETY: see the module.
        unsafe {
            if !self.has_field_at_index(index) {
                return default;
            }
            let Str { ptr, len, .. } = *node::at(self.node, Self::field(index).offset);
            StringView {
                ptr,
                len: len as usize,
            }
        }
    }
    /// Copies the string into the message.
    #[inline(always)]
    pub unsafe fn set_base_field_string_at_index(self, index: u32, value: StringView) {
        // SAFETY: see the module. The caller's string is not part of this message.
        unsafe {
            self.select(index);
            node::set_bytes(self.block, self.node, Self::slot(index), value.as_ref());
        }
    }

    /// Keeps the buffer if it is large.
    pub(super) unsafe fn set_buffer(self, index: u32, value: Vec<u8>) {
        // SAFETY: see the module.
        unsafe {
            self.select(index);
            node::set_buffer(self.block, self.node, Self::slot(index), value);
        }
    }

    #[inline(always)]
    pub unsafe fn get_message_at_index<U>(self, index: u32) -> Option<MessagePtr<U>> {
        // SAFETY: see the module.
        unsafe {
            self.has_field_at_index(index).then(|| {
                let child = *node::at::<*mut Node>(self.node, Self::field(index).offset);
                MessagePtr::new(child, self.block)
            })
        }
    }
    /// Sets a child whose memory has been joined to this message.
    pub(super) unsafe fn set_message(self, index: u32, child: *mut Node) {
        // SAFETY: see the module.
        unsafe {
            self.select(index);
            node::set_child(
                self.block,
                self.node,
                Self::slot(index),
                child,
                table::<T>(),
            );
        }
    }
    #[inline(always)]
    pub unsafe fn get_or_create_mutable_message_at_index<U: AssociatedMiniTable>(
        self,
        index: u32,
        _: &Arena,
    ) -> Option<ChildMutPtr<U>> {
        // SAFETY: see the module.
        unsafe {
            if !self.has_field_at_index(index) {
                self.select(index);
            }
            let child = node::child_mut(self.block, self.node, Self::slot(index), table::<U>());
            Some(ChildMutPtr(MessagePtr::new(child, self.block)))
        }
    }

    #[inline(always)]
    unsafe fn list(self, index: u32) -> Option<*mut List> {
        // SAFETY: see the module.
        unsafe {
            self.has_field_at_index(index)
                .then(|| node::at(self.node, Self::field(index).offset))
        }
    }
    #[inline(always)]
    pub unsafe fn get_array_at_index(self, index: u32) -> Option<RawRepeatedField> {
        // SAFETY: see the module.
        unsafe { self.list(index).map(<*mut List>::cast_const) }.map(<*const List>::cast)
    }
    #[inline(always)]
    pub unsafe fn get_or_create_mutable_array_at_index(
        self,
        index: u32,
        _: &Arena,
    ) -> Option<RawRepeatedField> {
        // SAFETY: see the module.
        let list = unsafe { node::list_mut(self.node, Self::slot(index)) };
        Some(list.cast_const().cast())
    }
    #[inline(always)]
    fn map(list: *mut List, index: u32) -> RawMap {
        RawMap::new(list, Self::field(index))
    }
    #[inline(always)]
    pub unsafe fn get_map_at_index(self, index: u32) -> Option<RawMap> {
        // SAFETY: see the module.
        unsafe { self.list(index) }.map(|list| Self::map(list, index))
    }
    #[inline(always)]
    pub unsafe fn get_or_create_mutable_map_at_index(
        self,
        index: u32,
        _: &Arena,
    ) -> Option<RawMap> {
        // SAFETY: see the module.
        let list = unsafe { node::list_mut(self.node, Self::slot(index)) };
        Some(Self::map(list, index))
    }

    /// Removes all fields.
    pub unsafe fn clear(self) {
        // SAFETY: see the module.
        unsafe {
            let t = table::<T>();
            let used = copy::usage(self.node, t).owned;
            Header::waste(self.block, used - t.size as usize);
            node::clear_node(self.node, t.words);
        }
    }
    /// Replaces this message with a copy of `src`, which is not part of it.
    pub unsafe fn deep_copy(self, src: Self, _: &Arena) -> bool {
        // SAFETY: see the module.
        unsafe {
            self.clear();
            copy::into(self.block, self.node, src.node, table::<T>());
        }
        true
    }
}

/// The table of `T`, as part of the type.
pub(super) struct Of<T>(PhantomData<fn() -> T>);
impl<T> Clone for Of<T> {
    fn clone(&self) -> Self {
        Of(PhantomData)
    }
}
// SAFETY: the table is the one that generated code has for this type.
unsafe impl<T: AssociatedMiniTable> Describe for Of<T> {
    #[inline(always)]
    fn table(&self) -> &'static Table {
        table::<T>()
    }
}

/// An owned message. Clones share the memory until one changes.
#[repr(transparent)]
pub struct OwnedMessageInner<T: AssociatedMiniTable>(pub(super) Owned<Of<T>>);

impl<T: AssociatedMiniTable> Default for OwnedMessageInner<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T: AssociatedMiniTable> Debug for OwnedMessageInner<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OwnedMessageInner")
    }
}
#[allow(
    clippy::missing_safety_doc,
    reason = "the module states the contract of all accessors"
)]
impl<T: AssociatedMiniTable> OwnedMessageInner<T> {
    #[inline]
    pub fn new() -> Self {
        Self(Owned::new(Of(PhantomData)))
    }
    #[inline(always)]
    pub(super) fn parse(
        data: &[u8],
        partial: bool,
        also: impl Fn(*const Node) -> bool,
    ) -> Result<Self, Failure> {
        let options = Options {
            partial,
            ..Options::default()
        };
        Owned::parse_if(Of(PhantomData), data, options, also).map(Self)
    }
    pub(super) fn parse_parts(data: &[&[u8]], partial: bool) -> Result<Self, Failure> {
        let options = Options {
            partial,
            ..Options::default()
        };
        Owned::parse_parts(Of(PhantomData), data, options).map(Self)
    }
    pub(super) fn parse_pinned(data: bytes::Bytes, partial: bool) -> Result<Self, Failure> {
        let options = Options {
            partial,
            ..Options::default()
        };
        Owned::parse_pinned(Of(PhantomData), data, options).map(Self)
    }

    /// For reading only.
    #[inline(always)]
    pub fn ptr(&self) -> MessagePtr<T> {
        MessagePtr::new(self.0.root().cast_mut(), ptr::null_mut())
    }
    /// The entry to changes. This may move the message.
    #[inline(always)]
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        let (block, node) = self.0.edit();
        MessagePtr::new(node, block)
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr().raw()
    }
    /// Generated code calls this with a pointer from `ptr_mut` at hand, so it
    /// does not move the message.
    #[inline(always)]
    pub fn arena(&mut self) -> &Arena {
        self.0.edit_in_place();
        // SAFETY: `Arena` is a transparent wrapper of this pointer.
        unsafe { &*ptr::from_mut(self.0.block_mut()).cast::<Arena>() }
    }

    // What prepare_rust_out adds for the default kernel, in terms of this one.

    /// Replaces the message, and returns whether `data` was valid.
    #[doc(hidden)]
    pub fn try_load_fresh(&mut self, data: &[u8]) -> bool {
        let parsed = Self::parse(data, false, |_| true);
        parsed.map(|new| *self = new).is_ok()
    }
    #[doc(hidden)]
    pub fn reset_for_parse(&mut self) {
        *self = Self::new();
    }
    /// The bytes that the message was parsed from, unless it changed.
    #[doc(hidden)]
    pub fn verified(&self) -> Option<(MiniTablePtr, &[u8])> {
        Some((MiniTablePtr::dangling(), self.0.input()?))
    }
    #[doc(hidden)]
    #[inline(always)]
    pub fn clone_wire(&self) -> Option<Self> {
        Some(Self(self.0.clone()))
    }
    #[doc(hidden)]
    #[inline(always)]
    pub fn repeated_bytes<U>(&self, _: u32) -> Option<crate::RepeatedView<'_, U>> {
        None
    }
    #[inline(always)]
    pub unsafe fn has_field_at_index(&self, index: u32) -> bool {
        // SAFETY: see the module.
        unsafe { self.ptr().has_field_at_index(index) }
    }
    #[inline(always)]
    pub unsafe fn get_string_at_index(&self, index: u32, default: StringView) -> StringView {
        // SAFETY: see the module.
        unsafe { self.ptr().get_string_at_index(index, default) }
    }
    #[inline(always)]
    pub unsafe fn child_view<U>(&self, index: u32) -> Option<MessageViewInner<'_, U>> {
        // SAFETY: see the module.
        unsafe { self.ptr().get_message_at_index::<U>(index) }.map(|child| MessageViewInner {
            node: child.node,
            of: PhantomData,
        })
    }
}

/// The unchanged input of a message.
///
/// # Safety
/// The message lives for `'a`, and nobody changes it.
pub(super) unsafe fn input<'a>(m: *const Node) -> Option<&'a [u8]> {
    // SAFETY: by the contract.
    unsafe {
        let Node { src, src_len, .. } = *m;
        (!src.is_null()).then(|| std::slice::from_raw_parts(src, src_len as usize))
    }
}

/// Names a type without a promise about its lifetimes or threads.
type Unbound<T> = fn() -> T;

/// Exclusive access to a message, which another one may contain.
pub struct MessageMutInner<'msg, T> {
    pub(super) ptr: MessagePtr<T>,
    pub(super) arena: Arena,
    borrow: PhantomData<(&'msg mut (), Unbound<T>)>,
}
impl<T> Debug for MessageMutInner<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Debug::fmt(&self.ptr, f)
    }
}
impl<'msg, T> MessageMutInner<'msg, T> {
    #[inline(always)]
    fn new(ptr: MessagePtr<T>, arena: Arena) -> Self {
        Self {
            ptr,
            arena,
            borrow: PhantomData,
        }
    }
    /// Generated code also calls this with a pointer to a child at hand, so it
    /// does not move the message.
    #[inline(always)]
    pub fn mut_of_owned(owned: &'msg mut OwnedMessageInner<T>) -> Self
    where
        T: AssociatedMiniTable,
    {
        let (block, node) = owned.0.edit_in_place();
        Self::new(MessagePtr::new(node, block), Arena(*owned.0.block_mut()))
    }
    /// The same for a new round of changes. This may move the message, to drop
    /// what earlier changes left behind.
    #[doc(hidden)]
    #[inline(always)]
    pub fn mut_afresh(owned: &'msg mut OwnedMessageInner<T>) -> Self
    where
        T: AssociatedMiniTable,
    {
        let ptr = owned.ptr_mut();
        Self::new(ptr, Arena(*owned.0.block_mut()))
    }
    #[inline(always)]
    pub fn from_parent<P>(parent: MessageMutInner<'msg, P>, child: ChildMutPtr<T>) -> Self {
        Self::new(child.0, parent.arena)
    }
    /// # Safety
    /// `ptr` is a live message in `arena`. Nothing else accesses it, or changes
    /// the arena, for `'msg`.
    #[inline(always)]
    pub unsafe fn wrap(ptr: MessagePtr<T>, arena: &'msg Arena) -> Self {
        Self::new(MessagePtr::new(ptr.node, arena.header()), *arena)
    }
    /// # Safety
    /// As for `wrap`. The message has its block.
    #[inline(always)]
    pub(super) unsafe fn of(ptr: MessagePtr<T>) -> Self {
        // SAFETY: the block of a message is never null.
        Self::new(ptr, Arena(unsafe { NonNull::new_unchecked(ptr.block) }))
    }
    #[inline(always)]
    pub fn ptr_mut(&mut self) -> MessagePtr<T> {
        self.ptr
    }
    #[inline(always)]
    pub fn ptr(&self) -> MessagePtr<T> {
        self.ptr
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr.raw()
    }
    #[inline(always)]
    pub fn arena(&self) -> &Arena {
        &self.arena
    }
    #[inline(always)]
    pub fn as_view(&self) -> MessageViewInner<'_, T> {
        MessageViewInner {
            node: self.ptr.node,
            of: PhantomData,
        }
    }
    #[inline(always)]
    pub fn into_view(self) -> MessageViewInner<'msg, T> {
        MessageViewInner {
            node: self.ptr.node,
            of: PhantomData,
        }
    }
    #[inline(always)]
    pub fn reborrow(&mut self) -> MessageMutInner<'_, T> {
        MessageMutInner::new(self.ptr, self.arena)
    }
}

/// Shared access to a message.
pub struct MessageViewInner<'msg, T> {
    node: *const Node,
    of: PhantomData<(&'msg (), Unbound<T>)>,
}
impl<T> Copy for MessageViewInner<'_, T> {}
impl<T> Clone for MessageViewInner<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Debug for MessageViewInner<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Pointer::fmt(&self.node, f)
    }
}
/// The view of a message that is not set.
impl<T> Default for MessageViewInner<'static, T> {
    #[inline(always)]
    fn default() -> Self {
        Self {
            node: node::unset(),
            of: PhantomData,
        }
    }
}
impl<'msg, T> MessageViewInner<'msg, T> {
    /// # Safety
    /// The message lives for `'msg`, and nobody changes it.
    #[inline(always)]
    pub unsafe fn wrap(ptr: MessagePtr<T>) -> Self {
        Self {
            node: ptr.node,
            of: PhantomData,
        }
    }
    #[inline(always)]
    pub fn view_of_owned(owned: &'msg OwnedMessageInner<T>) -> Self
    where
        T: AssociatedMiniTable,
    {
        Self {
            node: owned.0.root(),
            of: PhantomData,
        }
    }
    #[inline(always)]
    pub fn ptr(&self) -> MessagePtr<T> {
        MessagePtr::new(self.node.cast_mut(), ptr::null_mut())
    }
    pub fn raw(&self) -> RawMessage {
        self.ptr().raw()
    }
    /// See [`OwnedMessageInner::verified`].
    #[doc(hidden)]
    pub fn verified(&self) -> Option<(MiniTablePtr, &'msg [u8])> {
        // SAFETY: the view borrows the message.
        Some((MiniTablePtr::dangling(), unsafe { input(self.node) }?))
    }
    /// # Safety
    /// See the module.
    #[inline(always)]
    pub unsafe fn get_string_at_index(&self, index: u32, default: StringView) -> StringView
    where
        T: AssociatedMiniTable,
    {
        // SAFETY: see the module.
        unsafe { self.ptr().get_string_at_index(index, default) }
    }
}
