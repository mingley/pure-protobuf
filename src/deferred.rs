//! Collection fields whose storage does not exist yet.
//!
//! A message can keep most of its fields in one box and leave it out while
//! they are empty. `foo_mut()` alone changes nothing on the wire, so it does
//! not have to make that box. The first write does.

#[cfg(not(pbrs_std))]
use alloc::boxed::Box;
use core::any::Any;

/// The place that will hold the storage, with its type erased so that public
/// mutators do not name a private type of the generated code.
#[doc(hidden)]
pub type ColdSlot = dyn Any + Send + Sync;

/// A collection `F` that `open` creates inside `slot`.
pub(crate) struct Deferred<'msg, F> {
    slot: &'msg mut ColdSlot,
    open: fn(&mut ColdSlot) -> &mut F,
}

impl<'msg, F> Deferred<'msg, F> {
    #[inline(always)]
    pub(crate) fn new(slot: &'msg mut ColdSlot, open: fn(&mut ColdSlot) -> &mut F) -> Self {
        Self { slot, open }
    }

    #[inline(always)]
    pub(crate) fn open(self) -> &'msg mut F {
        (self.open)(self.slot)
    }
}

/// Create the grouped fields of a message, or return the existing ones.
#[doc(hidden)]
#[inline(always)]
#[allow(clippy::expect_used, reason = "generated code passes its own slot")]
pub fn open_cold<T: Default + Send + Sync + 'static>(slot: &mut ColdSlot) -> &mut T {
    slot.downcast_mut::<Option<Box<T>>>()
        .expect("the slot of this message")
        .get_or_insert_with(crate::rt::default_box)
}
