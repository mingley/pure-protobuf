//! Lists, behind `RepeatedView` and `RepeatedMut`.
//!
//! # Safety
//!
//! A raw list is a field of a live message, with values of `T`. The mutator
//! that calls has the only access to that message, and passes its arena.

use super::bytes_to_view;
use super::collection::{KernelCodec, buffer, is_text, read, store, text, width};
use super::message::Arena;
use crate::kernel::block::Header;
use crate::kernel::list as lists;
use crate::kernel::node::{self, List, Node};
use crate::kernel::{
    copy,
    table::{Field, Kind},
};
use crate::proxied::{Mut, MutProxied, Proxied, View};
use crate::string::{ProtoBytes, ProtoString};
use std::marker::PhantomData;

pub type RawRepeatedField = *const RawArrayInner;

/// A list in a message.
#[repr(transparent)]
pub struct RawArrayInner {
    pub(crate) items: Items,
}
#[repr(transparent)]
pub(crate) struct Items(List);
impl Items {
    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        self.0.len as usize
    }
}

#[derive(Clone, Copy)]
pub struct InnerRepeatedMut<'msg> {
    pub(crate) raw: RawRepeatedField,
    pub(crate) arena: &'msg Arena,
}
impl<'msg> InnerRepeatedMut<'msg> {
    #[inline(always)]
    pub fn new(raw: RawRepeatedField, arena: &'msg Arena) -> Self {
        Self { raw, arena }
    }
}

#[inline(always)]
pub fn empty_array<T>() -> crate::repeated::RepeatedView<'static, T> {
    crate::repeated::RepeatedView::from_slice(&[])
}

#[inline(always)]
fn list(raw: RawRepeatedField) -> *mut List {
    raw.cast_mut().cast()
}

/// Whether a list of `T` is an array of just that: numbers and bools. `T` may
/// borrow here, so there is no `TypeId`. Strings are the plain values that are
/// larger than a number.
#[inline(always)]
fn is_number<T>(codec: Option<KernelCodec<'_, T>>) -> bool {
    const NUMBER: usize = size_of::<u64>();
    const { assert!(size_of::<ProtoString>() > NUMBER && size_of::<ProtoBytes>() > NUMBER) };
    codec.is_none() && size_of::<T>() <= NUMBER
}
/// The values of a list of numbers.
#[inline(always)]
pub(crate) unsafe fn kernel_numbers<'msg, T>(
    raw: RawRepeatedField,
    codec: Option<KernelCodec<'_, T>>,
) -> Option<&'msg [T]> {
    // SAFETY: see the module. The caller borrows the list.
    is_number(codec).then(|| unsafe { (*list(raw)).as_slice::<T>() })
}

#[inline(always)]
pub(crate) unsafe fn kernel_repeated_get<'msg, T: Proxied + 'static>(
    raw: RawRepeatedField,
    index: usize,
    codec: Option<KernelCodec<'_, T>>,
) -> Option<View<'msg, T>> {
    // SAFETY: see the module.
    unsafe {
        let list = *list(raw);
        if index >= list.len as usize {
            return None;
        }
        if is_text::<T>() {
            // The strings may still be in the form of the wire.
            return bytes_to_view::<T>(lists::string(list, index));
        }
        read(list.ptr.add(index * width::<T>()), codec)
    }
}

pub(crate) unsafe fn kernel_repeated_get_mut<'msg, T: MutProxied + 'static>(
    raw: RawRepeatedField,
    index: usize,
    arena: &'msg Arena,
    codec: Option<KernelCodec<'_, T>>,
) -> Option<Mut<'msg, T>> {
    // SAFETY: see the module. Only messages have a mutable form here.
    unsafe {
        let codec = codec.filter(|c| c.table().is_some())?;
        if index >= (*list(raw)).len as usize {
            return None;
        }
        codec.edit(lists::message_mut(list(raw), index), arena.header())
    }
}

#[inline]
pub(crate) unsafe fn kernel_array_push<T: 'static>(
    raw: RawRepeatedField,
    value: T,
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) {
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        let place = grow(h, list(raw), width::<T>());
        store(value, place, h, codec);
        (*list(raw)).len += 1;
    }
}
/// Space for one more value.
#[inline(always)]
unsafe fn grow(h: *mut Header, list: *mut List, width: usize) -> *mut u8 {
    // SAFETY: see the module.
    unsafe {
        // The capacity is negative for strings that are still in wire form.
        if (*list).len as i32 >= (*list).cap as i32 {
            node::reserve(h, list, 1, width);
        }
        (*list).ptr.add((*list).len as usize * width)
    }
}
/// Adds numbers without looking at each one. False when `T` is something else.
pub(crate) unsafe fn kernel_array_extend_numbers<T>(
    raw: RawRepeatedField,
    values: &[T],
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) -> bool {
    if !is_number(codec) {
        return false;
    }
    if !values.is_empty() {
        let list = list(raw);
        // SAFETY: see the module. Numbers are stored as they are, and `values`
        // are in another message.
        unsafe {
            node::reserve(arena.header(), list, values.len(), size_of::<T>());
            let to = (*list).ptr.cast::<T>().add((*list).len as usize);
            to.copy_from_nonoverlapping(values.as_ptr(), values.len());
            (*list).len += values.len() as u32;
        }
    }
    true
}
/// Adds what an iterator returns.
#[inline]
pub(crate) unsafe fn kernel_array_extend<T: 'static>(
    raw: RawRepeatedField,
    values: impl Iterator<Item = T>,
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) {
    let (h, list) = (arena.header(), list(raw));
    // SAFETY: see the module. The iterator can fail, so the length is right
    // after each value.
    unsafe {
        let room = values.size_hint().0.min(1 << 16);
        if room != 0 {
            node::reserve(h, list, room, width::<T>());
        }
        for value in values {
            let place = grow(h, list, width::<T>());
            store(value, place, h, codec);
            (*list).len += 1;
        }
    }
}
/// Pushes a string that need not be owned first. Returns false when `T` is not
/// a string: any type can implement `IntoProxied` and claim to lend its bytes.
#[inline]
pub(crate) unsafe fn kernel_array_push_bytes<T: 'static>(
    raw: RawRepeatedField,
    bytes: &[u8],
    arena: &Arena,
) -> bool {
    if is_text::<T>() {
        // SAFETY: see the module.
        unsafe { lists::push_string(arena.header(), list(raw), bytes) }
    }
    is_text::<T>()
}
/// Pushes an empty message, which takes no allocation of its own. Returns
/// false when `T` is not a message.
#[inline]
pub(crate) unsafe fn kernel_array_push_default<T: 'static>(
    raw: RawRepeatedField,
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) -> bool {
    let Some(table) = codec.and_then(KernelCodec::table) else {
        return false;
    };
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        lists::push_new(h, list(raw), table);
    }
    true
}

pub(crate) unsafe fn kernel_repeated_set<T: 'static>(
    raw: RawRepeatedField,
    index: usize,
    value: T,
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) {
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        if let Some(bytes) = text(&value) {
            if bytes.len() < node::KEEP_FROM {
                lists::set_string(h, list(raw), index, bytes);
            } else {
                node::put_buffer(h, lists::string_place(h, list(raw), index), buffer(value));
            }
            return;
        }
        let List { ptr, len, .. } = *list(raw);
        assert!(index < len as usize, "index {index} of {len}");
        let place = ptr.add(index * width::<T>());
        if let Some(table) = codec.and_then(KernelCodec::table) {
            Header::waste(h, copy::usage(*place.cast::<*mut Node>(), table).owned);
        }
        store(value, place, h, codec);
    }
}

pub(crate) unsafe fn kernel_array_clear<T>(
    raw: RawRepeatedField,
    arena: &Arena,
    codec: Option<KernelCodec<'_, T>>,
) {
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        let list = list(raw);
        if codec.is_none() && !is_number(codec) {
            const TEXT: Field = Field::new(1, Kind::Bytes, 0).with(Field::REPEATED);
            lists::clear(h, list, &TEXT);
        } else if let Some(table) = codec.and_then(KernelCodec::table) {
            for &m in (*list).as_slice::<*mut Node>() {
                Header::waste(h, copy::usage(m, table).owned);
            }
        }
        (*list).len = 0;
    }
}

/// A list that is written before anyone can see it.
pub(super) struct NewList<T> {
    list: List,
    h: *mut Header,
    of: PhantomData<T>,
}
impl<T: 'static> NewList<T> {
    /// # Safety
    /// The caller has the only access to `h` while this lives.
    pub(super) unsafe fn new(h: *mut Header, room: usize) -> Self {
        let mut list = List::EMPTY;
        if room != 0 {
            // SAFETY: by the contract.
            unsafe { node::reserve(h, &mut list, room, width::<T>()) };
        }
        NewList {
            list,
            h,
            of: PhantomData,
        }
    }
    /// Adds all values, for which there is room.
    pub(super) fn fill(&mut self, values: Vec<T>, codec: Option<KernelCodec<'_, T>>) {
        if is_number(codec) && !values.is_empty() {
            assert!(values.len() <= self.list.cap as usize);
            // SAFETY: `new` got the only access and made the room. Numbers are
            // stored as they are.
            unsafe {
                let to = self.list.ptr.cast::<T>();
                to.copy_from_nonoverlapping(values.as_ptr(), values.len());
            }
            self.list.len = values.len() as u32;
        } else {
            values.into_iter().for_each(|value| self.push(value, codec));
        }
    }
    fn push(&mut self, value: T, codec: Option<KernelCodec<'_, T>>) {
        // SAFETY: `new` got the only access.
        unsafe {
            let place = grow(self.h, &mut self.list, width::<T>());
            store(value, place, self.h, codec);
            self.list.len += 1;
        }
    }
    pub(super) fn finish(self) -> List {
        self.list
    }
}
