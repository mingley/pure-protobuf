//! Capture the generated type at raw collection construction. Reading a
//! message uses the generated From impl and never assumes its Rust layout.
use super::{
    Arena, ArenaInner, FieldKind, MessageMutInner, MessagePtr, MessageViewInner, MsgData,
    UpbGetArena, UpbGetMessagePtrMut,
};
use crate::internal::{Enum, Private, entity_tag};
use crate::proxied::{Mut, MutProxied, Proxied, View};
use crate::string::{ProtoBytes, ProtoString};
use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;

// Downcast the Option so we can move the value without a heap allocation
// or a pointer cast. The checks fold away for each concrete primitive.
#[inline]
pub(super) fn take<T: 'static>(slot: &mut dyn Any) -> Option<T> {
    slot.downcast_mut::<Option<T>>()?.take()
}

/// The bytes of a string or bytes element, before its container keeps them.
pub(super) enum Payload {
    /// The slot that holds them.
    Short(FieldKind),
    Long(Vec<u8>),
}

impl Payload {
    pub(super) fn into_vec(self) -> Vec<u8> {
        match self {
            Self::Short(slot) => slot.string_bytes().unwrap_or_default().to_vec(),
            Self::Long(bytes) => bytes,
        }
    }
}

/// As below, unless dropping the value could run code of its owner.
#[inline(always)]
pub(super) fn plain<V: 'static>(value: &V) -> Option<FieldKind> {
    let any: &dyn Any = value;
    let foreign = match any.downcast_ref::<ProtoBytes>() {
        Some(v) => v.is_foreign(),
        None => any.downcast_ref::<ProtoString>()?.is_foreign(),
    };
    if foreign { None } else { short(value) }
}

/// A string or bytes element that fits in its slot.
#[inline(always)]
pub(super) fn short<V: 'static>(value: &V) -> Option<FieldKind> {
    let value: &dyn Any = value;
    let bytes = match value.downcast_ref::<ProtoBytes>() {
        Some(v) => v.as_bytes(),
        None => value.downcast_ref::<ProtoString>()?.as_bytes(),
    };
    FieldKind::short(bytes)
}

#[inline]
pub(super) fn store<V: 'static>(
    value: V,
    codec: Option<KernelCodec<'_, V>>,
    arena: Option<&Arena>,
    owner: impl FnOnce() -> Option<Rc<ArenaInner>>,
    bytes: impl FnOnce(Payload) -> FieldKind,
) -> FieldKind {
    if let Some(codec) = codec {
        return codec.store(value, arena, owner);
    }
    if let Some(slot) = short(&value) {
        // Dropping an external Bytes owner can invoke user code. Finish
        // the conversion before replacing any existing array entry.
        drop(value);
        return bytes(Payload::Short(slot));
    }
    let value: &mut dyn Any = &mut Some(value);
    if let Some(v) = take::<ProtoString>(value) {
        bytes(Payload::Long(v.into_vec()))
    } else if let Some(v) = take::<ProtoBytes>(value) {
        // As above.
        bytes(Payload::Long(v.into_vec()))
    } else if let Some(v) = take(value) {
        FieldKind::I32(v)
    } else if let Some(v) = take(value) {
        FieldKind::I64(v)
    } else if let Some(v) = take(value) {
        FieldKind::U32(v)
    } else if let Some(v) = take(value) {
        FieldKind::U64(v)
    } else if let Some(v) = take(value) {
        FieldKind::Bool(v)
    } else if let Some(v) = take(value) {
        FieldKind::F32(v)
    } else if let Some(v) = take(value) {
        FieldKind::F64(v)
    } else {
        FieldKind::Empty
    }
}

enum Value<'a, V> {
    Number(i32),
    Message(MessageViewInner<'a, V>),
}

// This object is a reference to a zero-sized tag, not an allocation per
// collection. Only enum and message fields require a generated conversion.
trait Convert<V>: Send + Sync {
    fn store(&self, value: V, arena: &Arena) -> FieldKind;
    fn read<'a>(&self, value: Value<'a, V>) -> Option<View<'a, V>>
    where
        V: Proxied;
    fn edit<'a>(&self, _: MessageMutInner<'a, V>) -> Option<Mut<'a, V>>
    where
        V: MutProxied,
    {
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

impl<V> KernelCodec<'_, V> {
    fn store(
        &self,
        value: V,
        arena: Option<&Arena>,
        owner: impl FnOnce() -> Option<Rc<ArenaInner>>,
    ) -> FieldKind {
        match arena {
            Some(arena) => self.0.store(value, arena),
            None => match owner() {
                Some(inner) => self.0.store(value, &Arena::from_owner(inner)),
                None => FieldKind::Empty,
            },
        }
    }

    /// # Safety
    /// A message slot must belong to a live collection of V and remain
    /// accessible without mutation for the returned view's lifetime.
    pub(crate) unsafe fn read<'a>(&self, slot: FieldKind) -> Option<View<'a, V>>
    where
        V: Proxied,
    {
        let input = match slot {
            FieldKind::I32(n) => Value::Number(n),
            FieldKind::Msg(raw) if !raw.is_null() => {
                let ptr = MessagePtr {
                    raw,
                    _phantom: PhantomData,
                };
                // SAFETY: the caller supplies the typed borrow of this slot.
                Value::Message(unsafe { MessageViewInner::wrap(ptr) })
            }
            _ => return None,
        };
        self.0.read(input)
    }

    /// # Safety
    /// The caller must have an exclusive borrow of this V for 'a and
    /// keep its owning arena live for that borrow.
    pub(crate) unsafe fn edit<'a>(&self, raw: *mut MsgData, arena: &'a Arena) -> Option<Mut<'a, V>>
    where
        V: MutProxied,
    {
        if raw.is_null() {
            return None;
        }
        let ptr = MessagePtr {
            raw,
            _phantom: PhantomData,
        };
        // SAFETY: the collection mutator supplies the exclusive slot borrow.
        self.0.edit(unsafe { MessageMutInner::wrap(ptr, arena) })
    }
}

#[doc(hidden)]
pub trait KernelCollectionValue<V> {
    fn codec<'a>() -> Option<KernelCodec<'a, V>>;
}
impl<V> KernelCollectionValue<V> for entity_tag::PrimitiveTag {
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        None
    }
}

impl<V> KernelCollectionValue<V> for entity_tag::EnumTag
where
    Self: Convert<V>,
{
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        Some(KernelCodec(&Self))
    }
}

impl<V> Convert<V> for entity_tag::EnumTag
where
    V: Enum + TryFrom<i32> + for<'a> Proxied<View<'a> = V>,
{
    fn store(&self, value: V, _: &Arena) -> FieldKind {
        FieldKind::I32(value.into())
    }
    fn read<'a>(&self, input: Value<'a, V>) -> Option<View<'a, V>> {
        let Value::Number(n) = input else { return None };
        V::try_from(n).ok()
    }
}

impl<V> KernelCollectionValue<V> for entity_tag::MessageTag
where
    Self: Convert<V>,
{
    fn codec<'a>() -> Option<KernelCodec<'a, V>> {
        Some(KernelCodec(&Self))
    }
}

impl<V> Convert<V> for entity_tag::MessageTag
where
    V: crate::message::Message + UpbGetArena + UpbGetMessagePtrMut<Msg = V>,
    for<'a> View<'a, V>: From<MessageViewInner<'a, V>>,
    for<'a> Mut<'a, V>: From<MessageMutInner<'a, V>>,
{
    fn store(&self, mut value: V, arena: &Arena) -> FieldKind {
        let child = value.get_ptr_mut(Private);
        // SAFETY: the caller supplied an owned V. Transfer before the empty
        // donor drops, just as for a singular generated child.
        unsafe { arena.fuse(value.get_arena(Private)) };
        FieldKind::Msg(child.raw)
    }
    fn read<'a>(&self, input: Value<'a, V>) -> Option<View<'a, V>> {
        let Value::Message(inner) = input else {
            return None;
        };
        Some(inner.into())
    }
    fn edit<'a>(&self, inner: MessageMutInner<'a, V>) -> Option<Mut<'a, V>> {
        Some(inner.into())
    }
}
