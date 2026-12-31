#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use std::fmt::Debug;

use super::byte_run::ArrayItems;
use super::collection::Payload;
use super::{
    Arena, FieldKind, RawArrayInner, RawRepeatedField, kernel_collection_value_to_view,
    release_bytes, retain_bytes,
};

#[derive(Clone, Copy, Debug)]
pub struct InnerRepeatedMut<'msg> {
    pub raw: RawRepeatedField,
    pub arena: &'msg Arena,
}

impl<'msg> InnerRepeatedMut<'msg> {
    pub fn new(raw: RawRepeatedField, arena: &'msg Arena) -> Self {
        Self { raw, arena }
    }
}

pub fn empty_array<T>() -> crate::repeated::RepeatedView<'static, T> {
    crate::repeated::RepeatedView::from_slice(&[])
}

/// Short values stay in their slot.
#[inline]
pub(super) fn store_bytes(array: &RawArrayInner, bytes: Payload) -> FieldKind {
    match bytes {
        Payload::Short(slot) => slot,
        Payload::Long(bytes) => FieldKind::Bytes(retain_bytes(&array.strs, bytes)),
    }
}

/// A string or bytes element of an array that has slots.
#[inline]
pub(super) fn slot_bytes<'a>(items: &'a ArrayItems, slot: &FieldKind) -> Option<&'a [u8]> {
    match *slot {
        FieldKind::ByteIndex { owner, index } => items.indexed(owner, index),
        // SAFETY: the array's arena retains this byte header.
        FieldKind::Bytes(p) => unsafe { p.as_ref() }.map(Vec::as_slice),
        FieldKind::Inline(ref value) => {
            // SAFETY: the slot belongs to `items`. Changing it or its vector
            // needs exclusive access, which the borrow for 'a rules out.
            Some(unsafe { &*std::ptr::from_ref(value.as_slice()) })
        }
        _ => None,
    }
}

pub(crate) fn kernel_array_push<T: 'static>(
    raw: RawRepeatedField,
    value: T,
    arena: Option<&Arena>,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) {
    write_array_value(raw, value, arena, kernel_codec, None);
}

#[inline]
fn write_array_value<T: 'static>(
    raw: RawRepeatedField,
    value: T,
    arena: Option<&Arena>,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
    index: Option<usize>,
) {
    // SAFETY: the repeated mutator keeps the array live and holds
    // its exclusive borrow throughout the update.
    unsafe {
        let arr = &*raw;
        // Converting a value can run user code, such as the destructor of
        // an external owner. Look up the slots again after that.
        let items = || arr.items.exclusive(|| arr.owner());
        // Check bounds before converting an enum or adopting a child arena.
        if let Some(i) = index {
            assert!(i < items().len(), "index {i} is out of bounds");
        }
        if let Some(item) = super::collection::plain(&value) {
            // The value drops in place at the end, because moving it out
            // costs more than the edit.
            match index {
                Some(i) => {
                    let old = std::mem::replace(&mut items()[i], item);
                    release_bytes(&arr.strs, old);
                }
                None => items().push(item),
            }
            return;
        }
        let item = super::collection::store(
            value,
            kernel_codec,
            arena,
            || arr.owner(),
            |bytes| {
                // Free the old header before a replacement can grow the vector.
                if let Some(i) = index {
                    let old = std::mem::replace(&mut items()[i], FieldKind::Empty);
                    release_bytes(&arr.strs, old);
                }
                store_bytes(arr, bytes)
            },
        );
        match index {
            Some(i) => items()[i] = item,
            None => items().push(item),
        }
    }
}

#[inline(always)]
pub(crate) unsafe fn kernel_repeated_get<'msg, T: crate::proxied::Proxied + 'static>(
    raw: RawRepeatedField,
    index: usize,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) -> Option<crate::proxied::View<'msg, T>> {
    // SAFETY: the raw repeated view keeps the array and its backing alive
    // for 'msg. The slice is borrowed from the owner, never from a slot.
    let array = unsafe { &*raw };
    if let Some(run) = array.items.untouched() {
        return super::reflect::bytes_to_view::<T>(run.get(index)?);
    }
    // SAFETY: the caller's contract is the same.
    unsafe { get_slot(array, index, kernel_codec) }
}

// Apart, so that a loop over a parsed list stays small.
#[inline(never)]
unsafe fn get_slot<'msg, T: crate::proxied::Proxied + 'static>(
    array: &'msg RawArrayInner,
    index: usize,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) -> Option<crate::proxied::View<'msg, T>> {
    // SAFETY: the view excludes writers for 'msg.
    let slot = unsafe { array.items.shared() }.get(index)?;
    if let Some(bytes) = slot_bytes(&array.items, slot) {
        return super::reflect::bytes_to_view::<T>(bytes);
    }
    unsafe { kernel_collection_value_to_view::<T>(*slot, kernel_codec) }
}

pub(crate) unsafe fn kernel_repeated_set<T: 'static>(
    raw: RawRepeatedField,
    index: usize,
    value: T,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) {
    write_array_value(raw, value, None, kernel_codec, Some(index));
}

pub(crate) unsafe fn kernel_repeated_get_mut<'msg, T: crate::proxied::MutProxied + 'static>(
    raw: RawRepeatedField,
    index: usize,
    arena: &'msg Arena,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) -> Option<crate::proxied::Mut<'msg, T>> {
    // SAFETY: the typed raw repeated mutator owns the exclusive borrow.
    let items = unsafe { (*raw).items.shared() };
    let FieldKind::Msg(p) = *items.get(index)? else {
        return None;
    };
    // SAFETY: the typed raw repeated mutator owns the exclusive borrow.
    unsafe { kernel_codec?.edit(p, arena) }
}
