//! Setters of strings, messages, lists and maps.
//!
//! # Safety
//!
//! As for the accessors in [`message`](super::message). `parent` has the only
//! access to its message.

use super::array::NewList;
use super::collection::{KernelCollectionValue, adopt};
use super::map::new_map;
use super::message::{MessageMutInner, MessagePtr, StringView};
use super::{AssociatedMiniTable, UpbGetArena, UpbGetMessagePtrMut};
use crate::internal::{EntityType, Private};
use crate::kernel::block::Header;
use crate::kernel::copy;
use crate::kernel::node::{self, List};
use crate::map::{Map, MapKey, MapValue};
use crate::message::Message;
use crate::proxied::IntoProxied;
use crate::repeated::Repeated;
use crate::string::{ProtoBytes, ProtoString};

/// A string outside of any message.
pub struct InnerProtoString(Vec<u8>);
impl From<&[u8]> for InnerProtoString {
    fn from(v: &[u8]) -> Self {
        Self(v.to_vec())
    }
}
impl ProtoString {
    #[doc(hidden)]
    pub fn into_inner(self, _private: Private) -> InnerProtoString {
        InnerProtoString(self.into_vec())
    }
    #[doc(hidden)]
    pub fn from_inner(_private: Private, inner: InnerProtoString) -> ProtoString {
        ProtoString::from_bytes(&inner.0)
    }
}
impl ProtoBytes {
    #[doc(hidden)]
    pub fn into_inner(self, _private: Private) -> InnerProtoString {
        InnerProtoString(self.into_vec())
    }
}

macro_rules! set_text {
    ($($name:ident $t:ty, $buffer:ident;)*) => { $(
        /// The value goes straight into the message's memory. It becomes an
        /// owned string first only when its type cannot lend its bytes, or
        /// when it is so large that the message keeps its buffer.
        ///
        /// # Safety
        /// See the module.
        #[inline]
        pub unsafe fn $name<P: Message + AssociatedMiniTable>(
            parent: MessageMutInner<'_, P>,
            index: u32,
            value: impl IntoProxied<$t>,
        ) {
            // SAFETY: see the module.
            unsafe {
                if let Some(bytes) = value.borrowed_bytes(Private) {
                    if bytes.len() < node::KEEP_FROM || !value.owns_bytes(Private) {
                        parent.ptr.set_base_field_string_at_index(index, StringView::from(bytes));
                        return;
                    }
                }
                let value = value.into_proxied(Private);
                if value.as_bytes().len() >= node::KEEP_FROM {
                    parent.ptr.set_buffer(index, value.$buffer());
                    return;
                }
                parent.ptr.set_base_field_string_at_index(index, StringView::from(value.as_bytes()));
            }
        }
    )* };
}
set_text! {
    message_set_string_field ProtoString, into_vec;
    message_set_bytes_field ProtoBytes, into_buffer;
}

/// The child keeps its address and its memory.
///
/// # Safety
/// See the module.
pub unsafe fn message_set_sub_message<P, T>(
    parent: MessageMutInner<'_, P>,
    index: u32,
    value: impl IntoProxied<T>,
) where
    P: Message + AssociatedMiniTable,
    T: Message + AssociatedMiniTable + UpbGetMessagePtrMut<Msg = T> + UpbGetArena,
{
    let child = value.into_proxied(Private);
    // SAFETY: see the module.
    unsafe {
        let child = adopt(parent.arena.header(), child);
        parent.ptr.set_message(index, child);
    }
}

/// Replaces a list or a map.
unsafe fn set_list<P: AssociatedMiniTable>(parent: MessagePtr<P>, index: u32, new: List) {
    let slot = MessagePtr::<P>::slot(index);
    // SAFETY: see the module.
    unsafe {
        if node::has(parent.node, index as usize) {
            let field = MessagePtr::<P>::field(index);
            Header::waste(parent.block, copy::owned_bytes(parent.node, field));
        }
        node::set(parent.node, slot, new);
    }
}

/// # Safety
/// See the module.
pub unsafe fn message_set_repeated_field<P, T>(
    parent: MessageMutInner<'_, P>,
    index: u32,
    value: impl IntoProxied<Repeated<T>>,
) where
    P: Message + AssociatedMiniTable,
    T: Clone + EntityType + 'static,
    T::Tag: KernelCollectionValue<T>,
{
    let values = value.into_proxied(Private).into_vec();
    let codec = <T::Tag as KernelCollectionValue<T>>::codec();
    // SAFETY: see the module.
    unsafe {
        let mut list = NewList::<T>::new(parent.arena.header(), values.len());
        list.fill(values, codec);
        set_list(parent.ptr, index, list.finish());
    }
}

/// # Safety
/// See the module.
pub unsafe fn message_set_map_field<P, K, V>(
    parent: MessageMutInner<'_, P>,
    index: u32,
    value: impl IntoProxied<Map<K, V>>,
) where
    P: Message + AssociatedMiniTable,
    K: MapKey,
    V: MapValue + EntityType,
    V::Tag: KernelCollectionValue<V>,
{
    let pairs = value.into_proxied(Private).into_unique_entries();
    let codec = <V::Tag as KernelCollectionValue<V>>::codec();
    // SAFETY: see the module.
    unsafe {
        let field = MessagePtr::<P>::field(index);
        let list = new_map(parent.arena.header(), field, pairs, codec);
        set_list(parent.ptr, index, list);
    }
}
