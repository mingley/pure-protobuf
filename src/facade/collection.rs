//! Values of lists and maps: from a Rust type to memory, and back to a view.
//!
//! `RepeatedView<T>` and `MapView<K, V>` do not know the message type of their
//! values. They get a [`KernelCodec`] where generated code still knows it. Plain
//! values need none, since their type says how they are stored.

use super::message::{MessageMutInner, MessagePtr, MessageViewInner};
use super::{AssociatedMiniTable, UpbGetMessagePtrMut, bytes_to_view, table};
use crate::internal::{Enum, Private, entity_tag};
use crate::kernel::block::Header;
use crate::kernel::node::{self, Node, Str};
use crate::kernel::table::Table;
use crate::proxied::{Mut, MutProxied, Proxied, View};
use crate::string::{ProtoBytes, ProtoString};
use std::any::{Any, TypeId};
use std::mem::forget;
use std::ptr;

/// Joins an owned message to the memory of `h`, without copying it.
///
/// # Safety
/// The caller has the only access to `h`, and `value` is not in there. `V`
/// is a generated owner: it holds an `OwnedMessageInner` and nothing else.
#[inline]
pub(super) unsafe fn adopt<V>(h: *mut Header, mut value: V) -> *mut Node
where
    V: UpbGetMessagePtrMut<Msg = V> + AssociatedMiniTable,
{
    // SAFETY: `get_ptr_mut` made `value` the only owner. Its memory now belongs
    // to `h`, so it must not be freed here.
    unsafe {
        let MessagePtr { node, block, .. } = value.get_ptr_mut(Private);
        let t = table::<V>();
        t.hints.learn_build(block, t.size as usize);
        Header::adopt(h, block);
        forget(value);
        node
    }
}

/// How an enum or a message is kept in a list or a map.
trait Convert<V>: Send + Sync {
    /// Writes `value`. `place` is not initialized.
    unsafe fn store(&self, value: V, place: *mut u8, h: *mut Header);
    /// None when a closed enum has no such value.
    unsafe fn read<'a>(&self, place: *const u8) -> Option<View<'a, V>>
    where
        V: Proxied;
    unsafe fn edit<'a>(&self, _: *mut Node, _: *mut Header) -> Option<Mut<'a, V>>
    where
        V: MutProxied,
    {
        None
    }
    /// The type of a message.
    fn table(&self) -> Option<&'static Table> {
        None
    }
}

#[doc(hidden)]
pub struct KernelCodec<'a, V>(&'a dyn Convert<V>);
impl<V> Copy for KernelCodec<'_, V> {}
impl<V> Clone for KernelCodec<'_, V> {
    fn clone(&self) -> Self {
        *self
    }
}

#[doc(hidden)]
pub trait KernelCollectionValue<V> {
    fn codec<'a>() -> Option<KernelCodec<'a, V>>;
}
impl<V> KernelCollectionValue<V> for entity_tag::PrimitiveTag {
    #[inline(always)]
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        None
    }
}
impl<V> KernelCollectionValue<V> for entity_tag::EnumTag
where
    Self: Convert<V>,
{
    #[inline(always)]
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        Some(KernelCodec(&Self))
    }
}
impl<V> KernelCollectionValue<V> for entity_tag::MessageTag
where
    Self: Convert<V>,
{
    #[inline(always)]
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        Some(KernelCodec(&Self))
    }
}

impl<V> Convert<V> for entity_tag::EnumTag
where
    V: Enum + TryFrom<i32> + for<'a> Proxied<View<'a> = V>,
{
    unsafe fn store(&self, value: V, place: *mut u8, _: *mut Header) {
        const { assert!(size_of::<V>() == size_of::<i32>()) };
        // SAFETY: enums take four bytes.
        unsafe { place.cast::<i32>().write(value.into()) }
    }
    #[inline(always)]
    unsafe fn read<'a>(&self, place: *const u8) -> Option<View<'a, V>> {
        // SAFETY: as above.
        V::try_from(unsafe { *place.cast::<i32>() }).ok()
    }
}

impl<V> Convert<V> for entity_tag::MessageTag
where
    V: crate::Message + AssociatedMiniTable + UpbGetMessagePtrMut<Msg = V>,
    for<'a> View<'a, V>: From<MessageViewInner<'a, V>>,
    for<'a> Mut<'a, V>: From<MessageMutInner<'a, V>>,
{
    unsafe fn store(&self, value: V, place: *mut u8, h: *mut Header) {
        // `width` tells messages and numbers apart by this.
        const { assert!(size_of::<V>() > size_of::<u64>()) };
        // SAFETY: a message is stored as a pointer to its node.
        unsafe { place.cast::<*mut Node>().write(adopt(h, value)) }
    }
    #[inline(always)]
    unsafe fn read<'a>(&self, place: *const u8) -> Option<View<'a, V>> {
        // SAFETY: as above. The caller borrows the message for `'a`.
        unsafe {
            let node = *place.cast::<*mut Node>();
            Some(MessageViewInner::wrap(MessagePtr::<V>::new(node, ptr::null_mut())).into())
        }
    }
    #[inline(always)]
    unsafe fn edit<'a>(&self, node: *mut Node, h: *mut Header) -> Option<Mut<'a, V>> {
        // SAFETY: the caller borrows the message for `'a`.
        Some(unsafe { MessageMutInner::of(MessagePtr::<V>::new(node, h)) }.into())
    }
    fn table(&self) -> Option<&'static Table> {
        Some(table::<V>())
    }
}

impl<V> KernelCodec<'_, V> {
    pub(super) fn table(self) -> Option<&'static Table> {
        self.0.table()
    }
    /// # Safety
    /// The caller borrows the message, which has this type, for `'a`.
    #[inline(always)]
    pub(super) unsafe fn edit<'a>(self, node: *mut Node, h: *mut Header) -> Option<Mut<'a, V>>
    where
        V: MutProxied,
    {
        // SAFETY: by the contract.
        unsafe { self.0.edit(node, h) }
    }
}

/// Bytes of a value in a list. An enum is an `i32` in both forms, and an owned
/// message, which is larger than any number, is stored as one pointer.
/// `MessageTag` and `EnumTag` check that.
#[inline(always)]
pub(super) fn width<T: 'static>() -> usize {
    if is_text::<T>() {
        size_of::<Str>()
    } else if size_of::<T>() > size_of::<u64>() {
        size_of::<*mut Node>()
    } else {
        size_of::<T>()
    }
}
/// Whether `T` is a string or bytes.
#[inline(always)]
pub(super) fn is_text<T: 'static>() -> bool {
    let ty = TypeId::of::<T>();
    ty == TypeId::of::<ProtoString>() || ty == TypeId::of::<ProtoBytes>()
}

/// Writes a value to a place that is not initialized.
///
/// # Safety
/// `place` has space for a value of `T`, in memory of `h`, to which the caller
/// has the only access.
#[inline(always)]
pub(super) unsafe fn store<T: 'static>(
    value: T,
    place: *mut u8,
    h: *mut Header,
    codec: Option<KernelCodec<'_, T>>,
) {
    // SAFETY: by the contract.
    unsafe {
        if let Some(codec) = codec {
            codec.0.store(value, place, h);
        } else if let Some(bytes) = text(&value) {
            let place = place.cast::<Str>();
            place.write(Str::EMPTY);
            if bytes.len() < node::KEEP_FROM {
                node::put(h, place, bytes);
            } else {
                node::put_buffer(h, place, buffer(value));
            }
        } else {
            place.cast::<T>().write(value);
        }
    }
}
/// The bytes of a string, in a buffer for the message to keep.
pub(super) fn buffer<T: 'static>(value: T) -> Vec<u8> {
    let mut value = Some(value);
    let value: &mut dyn Any = &mut value;
    if let Some(value) = value.downcast_mut::<Option<ProtoString>>() {
        value.take().map_or(Vec::new(), ProtoString::into_vec)
    } else if let Some(value) = value.downcast_mut::<Option<ProtoBytes>>() {
        value.take().map_or(Vec::new(), ProtoBytes::into_buffer)
    } else {
        Vec::new()
    }
}
/// The bytes of a string.
#[inline(always)]
pub(super) fn text<T: 'static>(value: &T) -> Option<&[u8]> {
    let value: &dyn Any = value;
    match value.downcast_ref::<ProtoString>() {
        Some(value) => Some(value.as_bytes()),
        None => Some(value.downcast_ref::<ProtoBytes>()?.as_bytes()),
    }
}

/// The view of a value. None when a closed enum has no such value.
///
/// # Safety
/// `place` holds a value of `T` that lives and does not change for `'a`.
#[inline(always)]
pub(super) unsafe fn read<'a, T: Proxied + 'static>(
    place: *const u8,
    codec: Option<KernelCodec<'_, T>>,
) -> Option<View<'a, T>> {
    // SAFETY: by the contract. The type of a plain value is its own view.
    unsafe {
        if let Some(codec) = codec {
            codec.0.read(place)
        } else if is_text::<T>() {
            bytes_to_view::<T>((*place.cast::<Str>()).as_slice())
        } else {
            debug_assert_eq!(size_of::<T>(), size_of::<View<'a, T>>());
            Some(std::mem::transmute_copy::<T, View<'a, T>>(
                &*place.cast::<T>(),
            ))
        }
    }
}
