//! Publication of a value that any reader may compute.

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::panic::{RefUnwindSafe, UnwindSafe};
use core::sync::atomic::{AtomicU8, Ordering};

const EMPTY: u8 = 0;
/// One thread is moving a finished value into the slot. It runs no other
/// code before it stores `READY`.
const MOVING: u8 = 1;
const READY: u8 = 2;

/// A cell for values that are cheap to compute twice.
///
/// `std::sync::OnceLock` pays for two locked instructions and an indirect
/// call on the first read. Here every reader that finds the cell empty
/// computes its own value. One of them publishes it with a single locked
/// instruction and the others drop theirs.
pub(crate) struct RaceCell<T> {
    value: UnsafeCell<MaybeUninit<T>>,
    state: AtomicU8,
}

// SAFETY: the slot is written through a shared reference only by the thread
// that moved the state from EMPTY to MOVING, and read only after an Acquire
// load sees the Release store of READY. A READY slot does not change again
// without exclusive access. T: Send lets another thread drop the value and
// T: Sync lets several read it.
unsafe impl<T: Send + Sync> Sync for RaceCell<T> {}

// The cell never exposes a partly written value, even after a panic. These
// are the bounds of OnceLock.
impl<T: RefUnwindSafe + UnwindSafe> RefUnwindSafe for RaceCell<T> {}
impl<T: UnwindSafe> UnwindSafe for RaceCell<T> {}

impl<T> RaceCell<T> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            value: UnsafeCell::new(MaybeUninit::uninit()),
            state: AtomicU8::new(EMPTY),
        }
    }

    /// Write a cell that holds `value` to `cell` without building it
    /// elsewhere first.
    ///
    /// # Safety
    ///
    /// `cell` must be valid for writes and aligned.
    #[inline(always)]
    pub(crate) unsafe fn write_ready(cell: *mut Self, value: T) {
        // SAFETY: the caller provides memory for the whole cell. Both fields
        // are written, and UnsafeCell and MaybeUninit have the layout of T.
        unsafe {
            (&raw mut (*cell).state).write(AtomicU8::new(READY));
            (&raw mut (*cell).value).cast::<T>().write(value);
        }
    }

    #[inline(always)]
    pub(crate) fn get(&self) -> Option<&T> {
        if self.state.load(Ordering::Acquire) != READY {
            return None;
        }
        // SAFETY: Acquire saw the READY store, so the value is complete.
        // Nothing writes to the slot while the cell is borrowed.
        Some(unsafe { (*self.value.get()).assume_init_ref() })
    }

    #[inline(always)]
    pub(crate) fn get_mut(&mut self) -> Option<&mut T> {
        if *self.state.get_mut() != READY {
            return None;
        }
        // SAFETY: READY means that the value is complete.
        Some(unsafe { self.value.get_mut().assume_init_mut() })
    }

    #[inline]
    pub(crate) fn get_or_init(&self, init: impl FnOnce() -> T) -> &T {
        match self.get() {
            Some(value) => value,
            None => self.publish(init()),
        }
    }

    #[inline(always)]
    fn publish(&self, value: T) -> &T {
        if self
            .state
            .compare_exchange(EMPTY, MOVING, Ordering::Acquire, Ordering::Acquire)
            .is_ok()
        {
            // SAFETY: this thread alone holds the MOVING state, and readers
            // wait for READY. The slot holds no value that needs a drop.
            unsafe { (*self.value.get()).write(value) };
            self.state.store(READY, Ordering::Release);
        } else {
            drop(value);
            self.wait();
        }
        // SAFETY: READY was stored by this thread or seen by `wait`.
        unsafe { (*self.value.get()).assume_init_ref() }
    }

    /// Another reader is moving its value. It is almost always done. If it
    /// was preempted, let it run, even below this thread's priority.
    #[inline(never)]
    #[cold]
    #[allow(
        clippy::disallowed_methods,
        reason = "the other thread needs one move to finish, not an executor"
    )]
    fn wait(&self) {
        let mut tries = 0u32;
        while self.state.load(Ordering::Acquire) != READY {
            match tries {
                0..64 => core::hint::spin_loop(),
                64..128 => std::thread::yield_now(),
                _ => std::thread::sleep(core::time::Duration::from_micros(100)),
            }
            tries = tries.saturating_add(1);
        }
    }
}

impl<T> From<T> for RaceCell<T> {
    #[inline]
    fn from(value: T) -> Self {
        Self {
            value: UnsafeCell::new(MaybeUninit::new(value)),
            state: AtomicU8::new(READY),
        }
    }
}

impl<T> Drop for RaceCell<T> {
    #[inline]
    fn drop(&mut self) {
        if *self.state.get_mut() == READY {
            // SAFETY: READY means that the value is complete, and nothing
            // reads the cell after this drop.
            unsafe { self.value.get_mut().assume_init_drop() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RaceCell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    struct Counted(Arc<AtomicUsize>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn racing_readers_agree_and_every_value_drops_once() {
        let rounds = if cfg!(miri) { 10 } else { 500 };
        for _ in 0..rounds {
            let made = AtomicUsize::new(0);
            let dropped = Arc::new(AtomicUsize::new(0));
            let cell = RaceCell::new();
            let start = Barrier::new(3);
            let address = |value: &Counted| core::ptr::from_ref(value) as usize;
            std::thread::scope(|scope| {
                let readers: Vec<_> = (0..3)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            address(cell.get_or_init(|| {
                                made.fetch_add(1, Ordering::Relaxed);
                                Counted(dropped.clone())
                            }))
                        })
                    })
                    .collect();
                for reader in readers {
                    assert_eq!(reader.join().unwrap(), address(cell.get().unwrap()));
                }
            });
            assert_eq!(
                dropped.load(Ordering::Relaxed) + 1,
                made.load(Ordering::Relaxed)
            );
            drop(cell);
            assert_eq!(dropped.load(Ordering::Relaxed), made.into_inner());
        }
    }

    #[test]
    fn a_panic_leaves_the_cell_empty() {
        let mut cell = RaceCell::<String>::new();
        let result = std::panic::catch_unwind(|| {
            cell.get_or_init(|| panic!("no value"));
        });
        assert!(result.is_err());
        assert!(cell.get_mut().is_none());
        assert_eq!(cell.get_or_init(|| "value".into()), "value");
        cell.get_mut().unwrap().push('s');
        assert_eq!(cell.get().unwrap(), "values");
        assert_eq!(RaceCell::from(7).get(), Some(&7));
    }
}
