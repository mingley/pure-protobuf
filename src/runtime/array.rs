#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::string::{ProtoBytes, ProtoString};
use std::fmt::Debug;

use super::{
    Arena, FieldKind, RawRepeatedField, adopt_owned_msg, kernel_collection_value_to_view,
    kernel_msg_ptr_to_mut, release_bytes, retain_bytes,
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
    enum_codec: Option<super::KernelEnumCodec<T>>,
) {
    write_array_value(raw, value, arena, enum_codec, None);
}

#[inline]
fn write_array_value<T: 'static>(
    raw: RawRepeatedField,
    value: T,
    arena: Option<&Arena>,
    enum_codec: Option<super::KernelEnumCodec<T>>,
    index: Option<usize>,
) {
    use std::any::TypeId;
    // SAFETY: the repeated mutator keeps the array live and holds the
    // exclusive borrow. Each pointer read checks the concrete type first
    // and transfers ownership once, forgetting the original value.
    unsafe {
        let arr = &*raw;
        let mut items = arr.items.borrow_mut();
        // Check bounds before converting an enum or adopting a child arena.
        let mut slot = index.map(|i| &mut items[i]);
        let mut store_bytes = |bytes: Vec<u8>| {
            // Free any array-owned header before retaining the new one.
            // Otherwise a replacement could grow a full header vector.
            if let Some(old) = slot.as_deref_mut() {
                release_bytes(&arr.strs, std::mem::replace(old, FieldKind::Empty));
            }
            FieldKind::Bytes(retain_bytes(&arr.strs, bytes))
        };
        // Primitive mutators always have a PrimitiveTag. Resolve these
        // types before consulting a codec on an opaque repeated view.
        let item = if TypeId::of::<T>() == TypeId::of::<ProtoString>() {
            let s = std::ptr::read(&value as *const T as *const ProtoString);
            std::mem::forget(value);
            store_bytes(s.as_bytes().to_vec())
        } else if TypeId::of::<T>() == TypeId::of::<i32>() {
            let v = std::ptr::read(&value as *const T as *const i32);
            std::mem::forget(value);
            FieldKind::I32(v)
        } else if TypeId::of::<T>() == TypeId::of::<i64>() {
            let v = std::ptr::read(&value as *const T as *const i64);
            std::mem::forget(value);
            FieldKind::I64(v)
        } else if TypeId::of::<T>() == TypeId::of::<bool>() {
            let v = std::ptr::read(&value as *const T as *const bool);
            std::mem::forget(value);
            FieldKind::Bool(v)
        } else if TypeId::of::<T>() == TypeId::of::<ProtoBytes>() {
            let s = std::ptr::read(&value as *const T as *const ProtoBytes);
            std::mem::forget(value);
            // A Bytes owner can run user code in Drop. Finish the copy
            // and release that owner before changing the destination.
            store_bytes(s.into_vec())
        } else if TypeId::of::<T>() == TypeId::of::<u32>() {
            let v = std::ptr::read(&value as *const T as *const u32);
            std::mem::forget(value);
            FieldKind::U32(v)
        } else if TypeId::of::<T>() == TypeId::of::<u64>() {
            let v = std::ptr::read(&value as *const T as *const u64);
            std::mem::forget(value);
            FieldKind::U64(v)
        } else if TypeId::of::<T>() == TypeId::of::<f32>() {
            let v = std::ptr::read(&value as *const T as *const f32);
            std::mem::forget(value);
            FieldKind::F32(v)
        } else if TypeId::of::<T>() == TypeId::of::<f64>() {
            let v = std::ptr::read(&value as *const T as *const f64);
            std::mem::forget(value);
            FieldKind::F64(v)
        } else if let Some(codec) = enum_codec {
            FieldKind::I32(codec.into_i32(value))
        } else {
            adopt_owned_msg(value, arena, || arr.owner())
        };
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
    enum_codec: Option<super::KernelEnumCodec<T>>,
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
    unsafe { kernel_collection_value_to_view::<'msg, T>(fk, enum_codec) }
}

pub(crate) unsafe fn kernel_repeated_set<T: 'static>(
    raw: RawRepeatedField,
    index: usize,
    value: T,
    enum_codec: Option<super::KernelEnumCodec<T>>,
) {
    write_array_value(raw, value, None, enum_codec, Some(index));
}

pub(crate) unsafe fn kernel_repeated_get_mut<'msg, T: crate::proxied::MutProxied + 'static>(
    raw: RawRepeatedField,
    index: usize,
    arena: &'msg Arena,
) -> Option<crate::proxied::Mut<'msg, T>> {
    let items = unsafe { (*raw).items.borrow() };
    let FieldKind::Msg(p) = *items.get(index)? else {
        return None;
    };
    if p.is_null() {
        return None;
    }
    unsafe { kernel_msg_ptr_to_mut::<T>(p, arena) }
}
