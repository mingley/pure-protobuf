//! One pointer to an arena and the root message inside it.
//!
//! A generated message and a deferred one publish their slots to concurrent
//! readers through this. A `OnceLock` would hold the message and its arena as
//! two more words, which are written apart and then moved together.

use super::{Arena, ArenaInner, MsgData};
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicPtr, Ordering};

type Handle = Option<Rc<ArenaInner>>;

const _: () = assert!(size_of::<Arena>() == size_of::<AtomicPtr<()>>());
const _: () = assert!(align_of::<Arena>() == align_of::<AtomicPtr<()>>());

/// Either null or an owned `Arena` with a root message.
#[derive(Default)]
#[repr(transparent)]
pub(in crate::runtime) struct Root(AtomicPtr<()>);

fn into_bits(arena: Arena) -> *mut () {
    let handle: Handle = arena.inner.take();
    // SAFETY: an optional `Rc` is one nullable pointer. This moves it.
    unsafe { std::mem::transmute::<Handle, *mut ()>(handle) }
}

impl Root {
    /// The root message and its arena. A shared caller may only read the
    /// message and must not use the arena.
    #[inline(always)]
    pub(in crate::runtime) fn get(&self) -> Option<(*mut MsgData, &Arena)> {
        // Everything that the publishing thread wrote is visible after this.
        if self.0.load(Ordering::Acquire).is_null() {
            return None;
        }
        // SAFETY: a published pointer has the representation of the arena's
        // only field, and only an exclusive borrow replaces it.
        let arena = unsafe { &*(&raw const self.0).cast::<Arena>() };
        // SAFETY: this only reads the handle, which no one is replacing.
        let owner = unsafe { (*arena.inner.as_ptr()).as_deref() }?;
        Some((owner.message.get()?, arena))
    }

    #[inline(always)]
    pub(in crate::runtime) fn is_set(&self) -> bool {
        !self.0.load(Ordering::Acquire).is_null()
    }

    /// The arena must have a root message.
    #[inline(always)]
    pub(in crate::runtime) fn set(&mut self, arena: Arena) {
        self.clear();
        *self.0.get_mut() = into_bits(arena);
    }

    /// Publish a root unless another reader was faster. `build` must return
    /// an arena with a root message.
    #[inline]
    pub(in crate::runtime) fn get_or_init(
        &self,
        build: impl FnOnce() -> Arena,
    ) -> (*mut MsgData, &Arena) {
        if !self.is_set() {
            self.publish(build());
        }
        #[allow(clippy::expect_used, reason = "just published")]
        self.get().expect("published root")
    }

    #[inline(never)]
    fn publish(&self, arena: Arena) {
        let new = into_bits(arena);
        let old = std::ptr::null_mut();
        if self
            .0
            .compare_exchange(old, new, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // SAFETY: no other thread saw this pointer. Release the arena
            // on the thread that built it.
            drop(unsafe { from_bits(new) });
        }
    }

    #[inline(always)]
    pub(in crate::runtime) fn clear(&mut self) {
        let old = std::mem::replace(self.0.get_mut(), std::ptr::null_mut());
        if !old.is_null() {
            // SAFETY: this was the only owner.
            drop(unsafe { from_bits(old) });
        }
    }
}

/// # Safety
/// The pointer must come from [`into_bits`] and be used once.
unsafe fn from_bits(bits: *mut ()) -> Arena {
    Arena {
        // SAFETY: the reverse of the conversion above.
        inner: Cell::new(unsafe { std::mem::transmute::<*mut (), Handle>(bits) }),
    }
}

impl Drop for Root {
    #[inline(always)]
    fn drop(&mut self) {
        self.clear();
    }
}

impl fmt::Debug for Root {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: a shared borrow of the owner covers its root message.
        let message = self.get().map(|(raw, _)| unsafe { &*raw });
        f.debug_tuple("Root").field(&message).finish()
    }
}
