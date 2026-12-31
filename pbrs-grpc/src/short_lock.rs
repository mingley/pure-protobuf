//! A mutex for short sections that asynchronous callers share.
//!
//! A caller may stop polling its call and keep it, as `select!` does. If the
//! call then holds a lock, or a fair lock has been handed to it, every other
//! call that needs the lock waits forever. [`Mutex::lock`] rules this out: it
//! never returns `Pending`, so a call is never suspended while it holds or
//! waits for one. It blocks the thread for the rare moment that another
//! thread is inside a section.
//!
//! While holding a guard, await nothing but other locks of this type. A guard
//! held across any other suspension can block the thread that has to resume it.

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicUsize, Ordering, fence};
use std::sync::{Condvar, PoisonError};
use tokio::sync::TryLockError;

/// Attempts before the thread sleeps. Sections last about a microsecond.
const SPINS: usize = 100;

/// The value is in tokio's mutex because its guards can move between
/// threads, so futures that hold one stay `Send`. Nothing waits in its fair
/// queue: handing the lock from thread to thread costs a wakeup each time.
#[derive(Debug, Default)]
pub(crate) struct Mutex<T> {
    value: tokio::sync::Mutex<T>,
    sleepers: Sleepers,
}

#[expect(
    clippy::disallowed_types,
    reason = "a Condvar needs it; it is only held to sleep or to wake a sleeper"
)]
type Turnstile = std::sync::Mutex<()>;

#[derive(Debug, Default)]
struct Sleepers {
    count: AtomicUsize,
    turnstile: Turnstile,
    freed: Condvar,
}

pub(crate) struct MutexGuard<'a, T> {
    // Fields drop in order: release the lock, then wake a sleeper.
    value: tokio::sync::MutexGuard<'a, T>,
    _wake: WakeOnDrop<'a>,
}

/// Wakes one thread that sleeps for the lock.
struct WakeOnDrop<'a>(&'a Sleepers);

impl<T> Mutex<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            value: tokio::sync::Mutex::new(value),
            sleepers: Sleepers::default(),
        }
    }

    pub(crate) fn try_lock(&self) -> Result<MutexGuard<'_, T>, TryLockError> {
        Ok(MutexGuard {
            value: self.value.try_lock()?,
            _wake: WakeOnDrop(&self.sleepers),
        })
    }

    /// Ready on the first poll. It is `async` so that it reads like the other
    /// locks here, and so that a guard can be held while awaiting another.
    #[expect(clippy::unused_async, reason = "callers treat it as any async lock")]
    pub(crate) async fn lock(&self) -> MutexGuard<'_, T> {
        for _ in 0..SPINS {
            if let Ok(guard) = self.try_lock() {
                return guard;
            }
            std::hint::spin_loop();
        }
        self.sleep()
    }

    #[cold]
    fn sleep(&self) -> MutexGuard<'_, T> {
        let sleepers = &self.sleepers;
        let mut turn = sleepers
            .turnstile
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sleepers.count.fetch_add(1, Ordering::Relaxed);
        // Either this thread sees the release below, or the release sees the
        // count and waits for the turnstile before it wakes a sleeper.
        fence(Ordering::SeqCst);
        let guard = loop {
            if let Ok(guard) = self.try_lock() {
                break guard;
            }
            #[cfg(not(test))]
            {
                turn = sleepers
                    .freed
                    .wait(turn)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            #[cfg(test)]
            {
                let limit = std::time::Duration::from_secs(10);
                let (next, waited) = sleepers
                    .freed
                    .wait_timeout(turn, limit)
                    .unwrap_or_else(PoisonError::into_inner);
                assert!(!waited.timed_out(), "a guard was held across a suspension");
                turn = next;
            }
        };
        sleepers.count.fetch_sub(1, Ordering::Relaxed);
        drop(turn);
        guard
    }
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl Drop for WakeOnDrop<'_> {
    fn drop(&mut self) {
        let sleepers = self.0;
        fence(Ordering::SeqCst);
        if sleepers.count.load(Ordering::Relaxed) != 0 {
            // A thread that found the lock taken sleeps before this returns.
            drop(
                sleepers
                    .turnstile
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );
            sleepers.freed.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Mutex;

    #[test]
    #[expect(clippy::disallowed_methods, reason = "plain threads, no executor")]
    fn contended_locks_are_exclusive_and_ready_on_the_first_poll() {
        let lock = Mutex::new(0_u32);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for turn in 0..2_000 {
                        let mut guard = crate::client::call::poll_now(std::pin::pin!(lock.lock()))
                            .expect("never pending");
                        let before = *guard;
                        if turn % 500 == 0 {
                            // Outlast the spin so that waiters park.
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                        *guard = before + 1;
                    }
                });
            }
        });
        assert_eq!(*lock.try_lock().expect("free"), 8_000);
    }
}
