#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::internal::{Private, SealedInternal};
use crate::message::{Message, MessageMut, MessageView};
use crate::proxied::IntoProxied;
use crate::string::{ProtoBytes, ProtoStr, ProtoString};

use super::{
    Arena, FieldKind, MessageMutInner, MessagePtr, MessageViewInner, MiniTableEnumPtr,
    MiniTablePtr, StringView, kernel_key_bytes, retain_bytes,
};

/// MiniTable associated with a generated message.
///
/// # Safety
/// `mini_table()` must return the table rust_out linked for this type.
pub unsafe trait AssociatedMiniTable {
    /// Protobuf name supplied by the Rust binding preparation step.
    /// Older and manually constructed tables have no schema identity.
    #[doc(hidden)]
    const PROTO_FULL_NAME: &'static str = "";

    fn mini_table() -> MiniTablePtr;
}

/// MiniTable associated with a generated enum.
///
/// # Safety
/// Only generated enums implement this.
pub unsafe trait AssociatedMiniTableEnum {
    fn mini_table() -> MiniTableEnumPtr {
        std::ptr::null()
    }
}

/// Access the arena that owns a message.
///
/// # Safety
/// The returned arena must outlive the message pointer.
pub unsafe trait UpbGetArena {
    fn get_arena(&mut self, _private: Private) -> &Arena;
}

/// Read pointer to the kernel message.
///
/// # Safety
/// The pointer must be valid for the lifetime of `self`.
pub unsafe trait UpbGetMessagePtr {
    type Msg;
    fn get_ptr(&self, _private: Private) -> MessagePtr<Self::Msg>;
    fn verified(&self, _: Private) -> Option<(MiniTablePtr, &[u8])> {
        None
    }
    fn canonical_wire(&self, p: Private) -> Option<&[u8]> {
        self.verified(p).map(|x| x.1)
    }
}

/// Mutable pointer to the kernel message.
///
/// # Safety
/// The pointer must be valid for exclusive mutation through `self`.
pub unsafe trait UpbGetMessagePtrMut {
    type Msg;
    fn get_ptr_mut(&mut self, _private: Private) -> MessagePtr<Self::Msg>;
    fn try_load_fresh(&mut self, _: Private, _: &[u8]) -> bool {
        false
    }

    /// Prepare for a replacement parse. Mutable proxies and raw wrappers
    /// clear in place because their arena can also own siblings. Generated
    /// owners can replace the whole tree, invalidating old raw pointers.
    #[doc(hidden)]
    fn reset_for_parse(&mut self, _private: Private)
    where
        Self: Sized + crate::Clear,
    {
        crate::Clear::clear(self);
    }
}

pub trait OwnedMessageInterop: SealedInternal {}
impl<T: Message> OwnedMessageInterop for T {}

pub trait MessageViewInterop<'msg>: SealedInternal {
    fn __unstable_as_raw_message(&self) -> *const std::ffi::c_void {
        std::ptr::null()
    }
    unsafe fn __unstable_wrap_raw_message(_raw: &'msg *const std::ffi::c_void) -> Self
    where
        Self: Sized,
    {
        unimplemented!("raw wrap")
    }
    unsafe fn __unstable_wrap_raw_message_unchecked_lifetime(_raw: *const std::ffi::c_void) -> Self
    where
        Self: Sized,
    {
        unimplemented!("raw wrap")
    }
}

pub trait MessageMutInterop<'msg>: SealedInternal {}
impl<'a, T: MessageMut<'a>> MessageMutInterop<'a> for T {}

impl<'a, T> MessageViewInterop<'a> for T
where
    Self: MessageView<'a> + From<MessageViewInner<'a, <Self as MessageView<'a>>::Message>>,
{
    fn __unstable_as_raw_message(&self) -> *const std::ffi::c_void {
        std::ptr::null()
    }
}

pub trait KernelMessage:
    AssociatedMiniTable + UpbGetArena + UpbGetMessagePtr + UpbGetMessagePtrMut + OwnedMessageInterop
{
}
impl<T> KernelMessage for T where
    T: AssociatedMiniTable
        + UpbGetArena
        + UpbGetMessagePtr
        + UpbGetMessagePtrMut
        + OwnedMessageInterop
{
}

pub trait KernelMessageView<'msg>:
    UpbGetMessagePtr + From<MessageViewInner<'msg, Self::KMessage>>
{
    type KMessage;
}
impl<'msg, T> KernelMessageView<'msg> for T
where
    T: UpbGetMessagePtr + From<MessageViewInner<'msg, T::Msg>>,
{
    type KMessage = T::Msg;
}

pub trait KernelMessageMut<'msg>:
    UpbGetMessagePtr + UpbGetMessagePtrMut + UpbGetArena + From<MessageMutInner<'msg, Self::KMessage>>
{
    type KMessage;
}
impl<'msg, T> KernelMessageMut<'msg> for T
where
    T: UpbGetMessagePtr
        + UpbGetMessagePtrMut
        + UpbGetArena
        + From<MessageMutInner<'msg, <T as UpbGetMessagePtr>::Msg>>,
{
    type KMessage = <T as UpbGetMessagePtr>::Msg;
}

pub fn debug_string<T: UpbGetMessagePtr>(_msg: &T) -> String {
    String::from("<msg>")
}

pub struct InnerProtoString(Vec<u8>, Arena);

impl InnerProtoString {
    pub fn into_raw_parts(self) -> (StringView, Arena) {
        let bytes = self.0;
        let arena = self.1;
        let ptr = arena.alloc_bytes(bytes);
        // SAFETY: ptr refers to storage owned by the returned arena.
        let view = unsafe { StringView::from((&*ptr).as_slice()) };
        (view, arena)
    }
}

impl From<&[u8]> for InnerProtoString {
    fn from(v: &[u8]) -> Self {
        Self(v.to_vec(), Arena::new())
    }
}

impl ProtoString {
    #[doc(hidden)]
    pub fn into_inner(self, _private: Private) -> InnerProtoString {
        InnerProtoString(self.into_vec(), Arena::new())
    }
    #[doc(hidden)]
    pub fn from_inner(_private: Private, inner: InnerProtoString) -> ProtoString {
        ProtoString::from_bytes(&inner.0)
    }
}

impl ProtoBytes {
    #[doc(hidden)]
    pub fn into_inner(self, _private: Private) -> InnerProtoString {
        InnerProtoString(self.into_vec(), Arena::new())
    }
}

// SAFETY: callers must keep the typed collection's backing arena alive for 'msg
// and retain its codec from construction. Primitive values inherit the
// storage/lifetime requirements of kernel_fieldkind_to_view.
pub(crate) unsafe fn kernel_collection_value_to_view<'msg, T: crate::proxied::Proxied + 'static>(
    fk: FieldKind,
    kernel_codec: Option<super::KernelCodec<'_, T>>,
) -> Option<crate::proxied::View<'msg, T>> {
    if let Some(codec) = kernel_codec {
        // SAFETY: the caller supplies a live slot of the type registered
        // by the raw collection constructor.
        return unsafe { codec.read(fk) };
    }
    // SAFETY: the caller keeps the collection's arena-owned storage alive for 'msg.
    unsafe { kernel_fieldkind_to_view::<'msg, T>(fk) }
}

pub(crate) unsafe fn kernel_fieldkind_to_view<'msg, T: crate::proxied::Proxied + 'static>(
    fk: FieldKind,
) -> Option<crate::proxied::View<'msg, T>> {
    use std::any::TypeId;
    unsafe {
        if TypeId::of::<T>() == TypeId::of::<i32>() {
            let v = match fk {
                FieldKind::I32(v) => v,
                FieldKind::U32(v) => v as i32,
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<i64>() {
            let v = match fk {
                FieldKind::I64(v) => v,
                FieldKind::U64(v) => v as i64,
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<u32>() {
            let v = match fk {
                FieldKind::U32(v) => v,
                FieldKind::I32(v) => v as u32,
                FieldKind::F32(v) => v.to_bits(),
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<u64>() {
            let v = match fk {
                FieldKind::U64(v) => v,
                FieldKind::I64(v) => v as u64,
                FieldKind::F64(v) => v.to_bits(),
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<bool>() {
            let FieldKind::Bool(v) = fk else { return None };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<f32>() {
            let v = match fk {
                FieldKind::F32(v) => v,
                FieldKind::U32(v) => f32::from_bits(v),
                FieldKind::I32(v) => f32::from_bits(v as u32),
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<f64>() {
            let v = match fk {
                FieldKind::F64(v) => v,
                FieldKind::U64(v) => f64::from_bits(v),
                FieldKind::I64(v) => f64::from_bits(v as u64),
                _ => return None,
            };
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<T>() == TypeId::of::<ProtoString>()
            || TypeId::of::<T>() == TypeId::of::<ProtoBytes>()
        {
            let FieldKind::Bytes(p) = fk else { return None };
            return bytes_to_view::<T>(p.as_ref()?);
        }
        // No numeric or message representation can be inferred from size.
        let _ = fk;
        None
    }
}

#[inline]
pub(crate) fn bytes_to_view<'msg, T: crate::proxied::Proxied + 'static>(
    bytes: &'msg [u8],
) -> Option<crate::proxied::View<'msg, T>> {
    use std::any::TypeId;
    // SAFETY: TypeId fixes T and therefore its associated View type.
    // In both cases the returned slice borrows its owner for 'msg.
    unsafe {
        if TypeId::of::<T>() == TypeId::of::<ProtoString>() {
            return Some(std::mem::transmute_copy(&ProtoStr::from_bytes(bytes)));
        }
        if TypeId::of::<T>() == TypeId::of::<ProtoBytes>() {
            return Some(std::mem::transmute_copy(&bytes));
        }
    }
    None
}

pub(crate) unsafe fn kernel_bytes_to_view<'msg, K: crate::proxied::Proxied + 'static>(
    bytes: &'msg [u8],
) -> Option<crate::proxied::View<'msg, K>> {
    use std::any::TypeId;
    unsafe {
        if TypeId::of::<K>() == TypeId::of::<i32>() && bytes.len() >= 4 {
            let v = i32::from_le_bytes(bytes[..4].try_into().ok()?);
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<K>() == TypeId::of::<i64>() && bytes.len() >= 8 {
            let v = i64::from_le_bytes(bytes[..8].try_into().ok()?);
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<K>() == TypeId::of::<u32>() && bytes.len() >= 4 {
            let v = u32::from_le_bytes(bytes[..4].try_into().ok()?);
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<K>() == TypeId::of::<u64>() && bytes.len() >= 8 {
            let v = u64::from_le_bytes(bytes[..8].try_into().ok()?);
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<K>() == TypeId::of::<bool>() && !bytes.is_empty() {
            let v = bytes[0] != 0;
            return Some(std::mem::transmute_copy(&v));
        }
        if TypeId::of::<K>() == TypeId::of::<ProtoString>() {
            let s = ProtoStr::from_bytes(bytes);
            return Some(std::mem::transmute_copy(&s));
        }
        None
    }
}

pub unsafe fn message_set_string_field<'msg, P: Message + AssociatedMiniTable>(
    parent: MessageMutInner<'msg, P>,
    index: u32,
    val: impl IntoProxied<ProtoString>,
) {
    let s = val.into_proxied(Private);
    unsafe {
        parent
            .ptr
            .set_base_field_string_at_index(index, StringView::from(s.as_bytes()));
    }
}

pub unsafe fn message_set_bytes_field<'msg, P: Message + AssociatedMiniTable>(
    parent: MessageMutInner<'msg, P>,
    index: u32,
    val: impl IntoProxied<ProtoBytes>,
) {
    let s = val.into_proxied(Private);
    unsafe {
        parent
            .ptr
            .set_base_field_string_at_index(index, StringView::from(s.as_bytes()));
    }
}

pub unsafe fn message_set_sub_message<
    'msg,
    P: Message + AssociatedMiniTable,
    T: Message + UpbGetMessagePtrMut + UpbGetArena,
>(
    parent: MessageMutInner<'msg, P>,
    index: u32,
    val: impl IntoProxied<T>,
) {
    let mut child = val.into_proxied(Private);
    let child_ptr = child.get_ptr_mut(Private);
    // SAFETY: the owned child is consumed here. Its only surviving pointer
    // is transferred to the parent before the empty donor drops.
    unsafe { parent.arena.fuse(child.get_arena(Private)) };
    unsafe {
        parent.ptr.set_base_field_message_at_index(index, child_ptr);
    }
}

pub unsafe fn message_set_repeated_field<
    'msg,
    P: Message + AssociatedMiniTable,
    T: Clone + crate::internal::EntityType + 'static,
>(
    parent: MessageMutInner<'msg, P>,
    index: u32,
    val: impl IntoProxied<crate::repeated::Repeated<T>>,
) where
    T::Tag: super::KernelCollectionValue<T>,
{
    let child = val.into_proxied(Private);
    let arr = parent.arena.alloc_array();
    let codec = <T::Tag as super::KernelCollectionValue<T>>::codec();
    // SAFETY: the new array has not been published. The parent keeps its
    // address and all adopted children alive through this initialization.
    let array = unsafe { &*arr };
    array
        .items
        .borrow_mut()
        .extend(child.into_vec().into_iter().map(|value| {
            super::collection::store(
                value,
                codec,
                Some(parent.arena),
                || None,
                |bytes| FieldKind::Bytes(retain_bytes(&array.strs, bytes)),
            )
        }));
    unsafe {
        parent.ptr.set_array_at_index(index, arr);
    }
}

pub unsafe fn message_set_map_field<
    'msg,
    P: Message + AssociatedMiniTable,
    K: crate::map::MapKey,
    V: crate::map::MapValue + crate::internal::EntityType,
>(
    parent: MessageMutInner<'msg, P>,
    index: u32,
    val: impl IntoProxied<crate::map::Map<K, V>>,
) where
    V::Tag: super::KernelCollectionValue<V>,
{
    let entries = val.into_proxied(Private).into_unique_entries();
    let m = parent.arena.alloc_map();
    let codec = <V::Tag as super::KernelCollectionValue<V>>::codec();
    // SAFETY: this arena owns the unpublished map. Keys are already
    // unique, so append without scanning all prior entries per insert.
    let map = unsafe { &*m };
    map.entries
        .borrow_mut()
        .extend(entries.into_iter().map(|(key, value)| {
            let kind = super::collection::store(
                value,
                codec,
                Some(parent.arena),
                || None,
                |bytes| FieldKind::Bytes(retain_bytes(&map.strs, bytes)),
            );
            (kernel_key_bytes(key), kind)
        }));
    unsafe {
        parent.ptr.set_map_at_index(index, m);
    }
}
