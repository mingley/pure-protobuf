//! What both message kernels share: traits that only name others, and values
//! that are made from bytes.
#![allow(
    clippy::unimplemented,
    reason = "raw pointers of other runtimes are not supported"
)]

use super::{
    AssociatedMiniTable, MessageMutInner, MessageViewInner, UpbGetArena, UpbGetMessagePtr,
    UpbGetMessagePtrMut,
};
use crate::internal::SealedInternal;
use crate::message::{Message, MessageMut, MessageView};
use crate::string::{ProtoBytes, ProtoStr, ProtoString};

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
