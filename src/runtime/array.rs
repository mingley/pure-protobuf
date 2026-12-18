#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use std::fmt::Debug;

use super::{
    Arena, FieldKind, RawRepeatedField, kernel_collection_value_to_view, release_bytes,
    retain_bytes,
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
        let mut items = arr.items.borrow_mut();
        // Check bounds before converting an enum or adopting a child arena.
        let mut slot = index.map(|i| &mut items[i]);
        let item = super::collection::store(
            value,
            kernel_codec,
            arena,
            || arr.owner(),
            |bytes| {
                // Free the old header before a replacement can grow the vector.
                if let Some(old) = slot.as_deref_mut() {
                    release_bytes(&arr.strs, std::mem::replace(old, FieldKind::Empty));
                }
                FieldKind::Bytes(retain_bytes(&arr.strs, bytes))
            },
        );
        if let Some(slot) = slot {
            *slot = item;
        } else {
            items.push(item);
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
    let fk = *array.items.borrow().get(index)?;
    if let FieldKind::ByteIndex { owner, index } = fk {
        return super::reflect::bytes_to_view::<T>(array.items.indexed(owner, index)?);
    }
    unsafe { kernel_collection_value_to_view::<T>(fk, kernel_codec) }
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
    let items = unsafe { (*raw).items.borrow() };
    let FieldKind::Msg(p) = *items.get(index)? else {
        return None;
    };
    // SAFETY: the typed raw repeated mutator owns the exclusive borrow.
    unsafe { kernel_codec?.edit(p, arena) }
}
