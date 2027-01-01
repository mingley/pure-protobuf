//! Parse, serialize, merge, copy and clear, for owners and proxies.

use super::message::{MessagePtr, OwnedMessageInner, input};
use super::{AssociatedMiniTable, UpbGetArena, UpbGetMessagePtr, UpbGetMessagePtrMut, table};
use crate::internal::{Private, SealedInternal};
use crate::kernel::block::Header;
use crate::kernel::node::{Node, UNKNOWN};
use crate::kernel::parse::PIN_FROM;
use crate::kernel::table::{Field, Kind, Table};
use crate::kernel::{Failure, copy, encode, merge, take};
use crate::message::{Clear, ClearAndParse, CopyFrom, MergeFrom, Serialize, TakeFrom};
use crate::proxied::{AsMut, AsView, View};
use crate::wire::WireOut;
use crate::{ParseError, SerializeError};

#[cold]
fn parse_error(failure: Failure) -> ParseError {
    ParseError::new(match failure {
        Failure::Memory => "message needs too much memory",
        Failure::Incomplete => "missing required field",
        _ => "malformed message",
    })
}
#[cold]
fn serialize_error(failure: Failure) -> SerializeError {
    SerializeError::new(match failure {
        Failure::Depth => "message nests too deeply",
        Failure::TooLong => "message is longer than 2 GiB",
        _ => "message cannot be written",
    })
}

/// The input of a message that did not change. This does not build a tiny one.
#[inline(always)]
fn unchanged<T: SealedInternal + UpbGetMessagePtr>(message: &T) -> Option<&[u8]> {
    // Only an owner has the first one.
    message.canonical_wire(Private).or_else(|| {
        // SAFETY: `message` borrows a live message.
        unsafe { input(message.get_ptr(Private).node) }
    })
}

/// As in Google's crate, a message without its required fields can be written.
impl<T: SealedInternal + UpbGetMessagePtr> Serialize for T {
    #[inline]
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        if let Some(unchanged) = unchanged(self) {
            return Ok(unchanged.to_vec());
        }
        // SAFETY: `self` borrows a live message of this type.
        let bytes =
            unsafe { encode::changed_to_vec(self.get_ptr(Private).node, table::<T::Msg>(), true) };
        bytes.map_err(serialize_error)
    }
    fn encode(&self, out: &mut impl WireOut) -> Result<(), SerializeError> {
        if let Some(unchanged) = unchanged(self) {
            out.put_slice(unchanged);
        } else {
            out.put_slice(&self.serialize()?);
        }
        Ok(())
    }
    fn serialized_len(&self) -> usize {
        if let Some(unchanged) = unchanged(self) {
            return unchanged.len();
        }
        // SAFETY: as above.
        let len =
            unsafe { encode::encoded_len_partial(self.get_ptr(Private).node, table::<T::Msg>()) };
        // Callers compare the length with a limit.
        len.unwrap_or(usize::MAX)
    }
    fn __message_eq(&self, other: &Self) -> bool {
        super::compare::equal(self, other)
    }
}

impl<T: SealedInternal + UpbGetMessagePtrMut> Clear for T {
    fn clear(&mut self) {
        if T::OWNED {
            // This does not copy a message that is shared.
            if let Ok(new) = T::from_inner(Private, OwnedMessageInner::new()) {
                *self = new;
            }
            return;
        }
        // SAFETY: `self` has the only access.
        unsafe { self.get_ptr_mut(Private).clear() }
    }
}

/// Whether messages of this type can lack a required field, at any depth.
fn can_be_incomplete(root: &'static Table) -> bool {
    let mut seen = vec![root];
    let mut next = 0;
    while let Some(&t) = seen.get(next) {
        next += 1;
        for f in t.fields {
            if f.is(Field::REQUIRED) {
                return true;
            }
            if matches!(f.kind, Kind::Msg | Kind::Group) {
                // SAFETY: such a field has a table.
                let child = unsafe { f.table() };
                if !seen.iter().any(|&t| std::ptr::eq(t, child)) {
                    seen.push(child);
                }
            }
        }
    }
    false
}

/// Input in one of the forms that callers have.
#[derive(Clone)]
enum Input<'a> {
    Slice(&'a [u8]),
    Shared(bytes::Bytes),
}
impl Input<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Input::Slice(data) => data,
            Input::Shared(data) => data,
        }
    }
    fn parse<T: AssociatedMiniTable>(self, partial: bool) -> Result<OwnedMessageInner<T>, Failure> {
        let new = match self {
            Input::Slice(data) => return OwnedMessageInner::parse(data, partial, is_valid::<T>),
            Input::Shared(data) if data.len() < PIN_FROM => {
                return OwnedMessageInner::parse(&data, partial, is_valid::<T>);
            }
            Input::Shared(data) => OwnedMessageInner::<T>::parse_pinned(data, partial)?,
        };
        if is_valid::<T>(new.ptr().node) {
            Ok(new)
        } else {
            Err(Failure::Malformed)
        }
    }
}

/// Checks the string extensions, which the engine keeps as unknown fields, of a
/// message that was just parsed.
#[inline(always)]
#[cfg_attr(
    not(feature = "rust-out-extensions"),
    expect(clippy::extra_unused_type_parameters, reason = "for the other case")
)]
fn is_valid<T: AssociatedMiniTable>(m: *const Node) -> bool {
    #[cfg(feature = "rust-out-extensions")]
    // SAFETY: the parser passes a live message.
    return unsafe { super::extension_text::valid::<T>(m) };
    #[cfg(not(feature = "rust-out-extensions"))]
    {
        let _ = m;
        true
    }
}

/// Adds input to a message. When it fails, the message is as before, unless
/// only a required field is missing.
fn merge_input<T>(target: &mut T, data: Input<'_>, partial: bool) -> Result<(), Failure>
where
    T: SealedInternal + UpbGetMessagePtrMut,
{
    let t = table::<T::Msg>();
    let MessagePtr { node, block, .. } = target.get_ptr_mut(Private);
    // SAFETY: `target` has the only access. The new message is a separate one
    // until its memory is joined.
    unsafe {
        let blank = is_blank(node, t);
        let input = data.clone();
        let mut new = data.parse::<T::Msg>(partial || !blank)?;
        if !merge::is_plain(node, new.ptr().node, t) {
            let old = encode::to_vec_partial(node, t)?;
            new = OwnedMessageInner::parse_parts(&[&old, input.bytes()], true)?;
            target.get_ptr_mut(Private).clear();
        }
        let new = if blank {
            match T::from_inner(Private, new) {
                Ok(new) => {
                    *target = new;
                    return Ok(());
                }
                Err(new) => new,
            }
        } else {
            new
        };
        let from = new.0.give(block);
        merge::merge(block, node, from, t, true);
        Header::waste(block, t.size as usize);
        if !partial && !blank && can_be_incomplete(t) && !copy::complete(node, t) {
            return Err(Failure::Incomplete);
        }
    }
    Ok(())
}
/// Whether no field is set.
unsafe fn is_blank(m: *const Node, t: &'static Table) -> bool {
    // SAFETY: the caller borrows the message.
    unsafe { (*m).has & UNKNOWN == 0 && crate::kernel::node::Present::new(m, t).next().is_none() }
}

impl<T> ClearAndParse for T
where
    T: SealedInternal + UpbGetMessagePtrMut + UpbGetArena,
{
    #[inline(always)]
    fn __parse_fresh(data: &[u8]) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        owner(OwnedMessageInner::parse(data, false, is_valid::<T::Msg>))
    }
    #[inline]
    fn __parse_fresh_shared(data: bytes::Bytes) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        owner(Input::Shared(data).parse(false))
    }
    #[inline]
    fn __parse_fresh_partial(data: &[u8]) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        owner(Input::Slice(data).parse(true))
    }
    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError> {
        replace(self, data, false)
    }
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        replace(self, data, true)
    }
    fn merge_from_bytes(&mut self, data: &[u8]) -> Result<(), ParseError> {
        merge_input(self, Input::Slice(data), false).map_err(parse_error)
    }
    fn merge_from_bytes_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        merge_input(self, Input::Slice(data), true).map_err(parse_error)
    }
    fn merge_from_bytes_shared(&mut self, data: bytes::Bytes) -> Result<(), ParseError> {
        merge_input(self, Input::Shared(data), false).map_err(parse_error)
    }
}
#[inline(always)]
fn owner<T: UpbGetMessagePtrMut>(
    parsed: Result<OwnedMessageInner<T::Msg>, Failure>,
) -> Result<T, ParseError> {
    match T::from_inner(Private, parsed.map_err(parse_error)?) {
        Ok(new) => Ok(new),
        // Only owners have a default value.
        Err(_) => Err(ParseError),
    }
}
/// Parses into a message whose old fields go away in any case.
fn replace<T>(target: &mut T, data: &[u8], partial: bool) -> Result<(), ParseError>
where
    T: SealedInternal + UpbGetMessagePtrMut,
{
    let new = match Input::Slice(data).parse::<T::Msg>(partial) {
        Ok(new) => T::from_inner(Private, new),
        Err(failure) => {
            Clear::clear(target);
            return Err(parse_error(failure));
        }
    };
    match new {
        Ok(new) => *target = new,
        Err(new) => {
            let ptr = target.get_ptr_mut(Private);
            // SAFETY: `target` has the only access.
            unsafe {
                ptr.clear();
                let from = new.0.give(ptr.block);
                merge::merge(ptr.block, ptr.node, from, table::<T::Msg>(), true);
                Header::waste(ptr.block, table::<T::Msg>().size as usize);
            }
        }
    }
    Ok(())
}

impl<T> CopyFrom for T
where
    T: SealedInternal + AsView + UpbGetArena + UpbGetMessagePtrMut<Msg = <T as AsView>::Proxied>,
    T::Proxied: AssociatedMiniTable,
    for<'a> View<'a, T::Proxied>: UpbGetMessagePtr<Msg = T::Proxied>,
{
    fn copy_from(&mut self, src: impl AsView<Proxied = Self::Proxied>) {
        let src = src.as_view();
        let from = src.get_ptr(Private);
        Clear::clear(self);
        let to = self.get_ptr_mut(Private);
        // SAFETY: `src` borrows another message for as long as this takes.
        unsafe {
            copy::into(to.block, to.node, from.node, table::<T::Proxied>());
        }
    }
}

impl<T> TakeFrom for T
where
    T: CopyFrom + Clear + AsMut + UpbGetMessagePtrMut,
    for<'a> crate::proxied::Mut<'a, <T as AsMut>::MutProxied>:
        Clear + UpbGetMessagePtrMut<Msg = <T as UpbGetMessagePtrMut>::Msg>,
{
    fn take_from(&mut self, mut src: impl AsMut<MutProxied = Self::Proxied>) {
        let mut src = src.as_mut();
        let from = src.get_ptr_mut(Private);
        self.clear();
        let to = self.get_ptr_mut(Private);
        // SAFETY: both borrows are exclusive, so these are two messages, and
        // they have one type.
        unsafe {
            let t = table::<<T as UpbGetMessagePtrMut>::Msg>();
            if !take::take(to.block, to.node, from.block, from.node, t) {
                copy::into(to.block, to.node, from.node, t);
                src.clear();
            }
        }
    }
}

impl<T> MergeFrom for T
where
    T: SealedInternal + AsView + UpbGetArena + UpbGetMessagePtrMut<Msg = <T as AsView>::Proxied>,
    T::Proxied: AssociatedMiniTable,
    for<'a> View<'a, T::Proxied>: UpbGetMessagePtr<Msg = T::Proxied>,
{
    /// # Panics
    /// When `src` could not be serialized. Nothing changes then.
    fn merge_from(&mut self, src: impl AsView<Proxied = Self::Proxied>) {
        let src = src.as_view();
        let from = src.get_ptr(Private).node;
        let t = table::<T::Proxied>();
        let to = self.get_ptr_mut(Private);
        // SAFETY: as in `copy_from`. The copy is part of this message.
        unsafe {
            if let Err(failure) = encode::encoded_len_partial(from, t) {
                unencodable(failure);
            }
            let copied = Header::alloc(to.block, t.size as usize).cast();
            copy::into(to.block, copied, from, t);
            merge::merge(to.block, to.node, copied, t, false);
            Header::waste(to.block, t.size as usize);
        }
    }
}
#[cold]
#[expect(clippy::panic, reason = "`merge_from` cannot return an error")]
fn unencodable(failure: Failure) -> ! {
    panic!(
        "the message to merge cannot be serialized: {}",
        serialize_error(failure)
    )
}
