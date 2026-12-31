//! Room for one value that is built where it will stay.
//!
//! A value assembled on the stack from small writes and then moved with
//! wide loads has to wait for every one of those writes. `OnceCell` can only
//! take a finished value.

use std::cell::{Cell, UnsafeCell};
use std::mem::MaybeUninit;

pub(super) struct Place<T> {
    full: Cell<bool>,
    value: UnsafeCell<MaybeUninit<T>>,
}

impl<T> Default for Place<T> {
    #[inline(always)]
    fn default() -> Self {
        Self {
            full: Cell::new(false),
            value: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }
}

impl<T> std::fmt::Debug for Place<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Place")
            .field("full", &self.full)
            .finish_non_exhaustive()
    }
}

impl<T> Place<T> {
    #[inline(always)]
    pub(super) fn is_full(&self) -> bool {
        self.full.get()
    }

    /// The value, if there is one. It stays at this address until the place
    /// is emptied. The pointer may also be used for writes.
    #[inline(always)]
    pub(super) fn get(&self) -> Option<*mut T> {
        self.full.get().then(|| self.value.get().cast())
    }

    /// Fill an empty place.
    ///
    /// # Safety
    /// `init` must write a whole value, or unwind.
    #[inline(always)]
    pub(super) unsafe fn fill(&self, init: impl FnOnce(*mut T)) -> *mut T {
        assert!(!self.full.get());
        let to = self.value.get().cast();
        init(to);
        self.full.set(true);
        to
    }

    #[inline(always)]
    pub(super) fn empty(&mut self) {
        if self.full.replace(false) {
            // SAFETY: the value was initialized, and nothing can reach it
            // through this place any more. It is dropped once.
            unsafe { self.value.get_mut().assume_init_drop() }
        }
    }
}

impl<T> Drop for Place<T> {
    #[inline]
    fn drop(&mut self) {
        self.empty();
    }
}
