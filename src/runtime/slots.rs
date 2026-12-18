#![expect(
    clippy::disallowed_types,
    reason = "synchronous kernel slots use only nonblocking try_read and try_write"
)]

use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError, TryLockResult};

// Generated messages and views can be read concurrently. A RefCell read
// modifies a non-atomic borrow count. Keep the raw borrow API and continue
// to reject a conflicting write immediately, including reentrant calls.
#[derive(Debug)]
pub struct SharedSlots<T>(RwLock<Vec<T>>);

impl<T> From<Vec<T>> for SharedSlots<T> {
    fn from(items: Vec<T>) -> Self {
        Self(RwLock::new(items))
    }
}

impl<T> SharedSlots<T> {
    #[inline]
    pub fn borrow(&self) -> RwLockReadGuard<'_, Vec<T>> {
        guard(self.0.try_read())
    }

    #[inline]
    pub fn borrow_mut(&self) -> RwLockWriteGuard<'_, Vec<T>> {
        guard(self.0.try_write())
    }
}

#[expect(
    clippy::panic,
    reason = "retain RefCell's panic on conflicting raw borrows"
)]
fn guard<G>(result: TryLockResult<G>) -> G {
    match result {
        Ok(guard) => guard,
        // As with RefCell, unwinding a write releases its borrow. The
        // generated APIs maintain valid slot contents across unwinding.
        Err(TryLockError::Poisoned(error)) => error.into_inner(),
        Err(TryLockError::WouldBlock) => panic!("conflicting collection borrow"),
    }
}
