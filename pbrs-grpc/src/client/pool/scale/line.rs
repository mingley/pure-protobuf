//! The calls that wait for room on a backend's connections, oldest first.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// A caller can stop polling its call without dropping it. When the first
/// call does not react for this long, the others stop waiting for it.
const STALL: Duration = Duration::from_millis(20);

#[derive(Default)]
pub(crate) struct Line {
    /// Calls in `state`, to pass by an empty line without locking.
    count: AtomicUsize,
    #[expect(clippy::disallowed_types, reason = "held only to change the queue")]
    state: std::sync::Mutex<State>,
}

#[derive(Default)]
struct State {
    next: u64,
    calls: BTreeMap<u64, Arc<Notify>>,
    /// When the first call was told of room that it has not looked for yet.
    told: Option<Instant>,
}

impl State {
    fn wake(&mut self) {
        let stalled = self.told.is_some_and(|told| told.elapsed() >= STALL);
        let count = if stalled { self.calls.len() } else { 1 };
        for call in self.calls.values().take(count) {
            call.notify_one();
        }
        if !self.calls.is_empty() {
            self.told.get_or_insert_with(Instant::now);
        }
    }
}

/// A place in the line. Dropping it gives the turn to the next call.
pub(super) struct Ticket<'a> {
    line: &'a Line,
    number: u64,
    pub(super) woken: Arc<Notify>,
}

impl Line {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count.load(Ordering::SeqCst) == 0
    }

    pub(super) fn join(&self) -> Ticket<'_> {
        let woken = Arc::new(Notify::new());
        // Counted first, so that a stream that ends from here on wakes it.
        self.count.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state();
        let number = state.next;
        state.next = number.wrapping_add(1);
        state.calls.insert(number, Arc::clone(&woken));
        Ticket {
            line: self,
            number,
            woken,
        }
    }

    /// There can be room now. Lets the first call look.
    pub(crate) fn wake(&self) {
        if !self.is_empty() {
            self.state().wake();
        }
    }
}

impl Ticket<'_> {
    /// Whether it is this call's turn.
    pub(super) fn may_look(&self) -> bool {
        let mut state = self.line.state();
        let first = state.calls.keys().next() == Some(&self.number);
        if first {
            state.told = None;
            return true;
        }
        if state.told.is_some_and(|told| told.elapsed() >= STALL) {
            return true;
        }
        // Finds out whether the first call still reacts.
        state.wake();
        false
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut state = self.line.state();
        let first = state.calls.keys().next() == Some(&self.number);
        state.calls.remove(&self.number);
        if first {
            state.told = None;
            state.wake();
        }
        drop(state);
        self.line.count.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::future::poll_immediate;
    use std::pin::pin;

    async fn woken(call: &Ticket<'_>) -> bool {
        poll_immediate(pin!(call.woken.notified())).await.is_some()
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_call_keeps_its_turn_until_it_leaves_or_stalls() {
        let line = Line::default();
        assert!(line.is_empty());
        let (one, two, three) = (line.join(), line.join(), line.join());
        assert!(one.may_look());
        assert!(!woken(&one).await);
        line.wake();
        assert!(woken(&one).await && !woken(&two).await && !woken(&three).await);
        assert!(one.may_look() && !two.may_look() && !three.may_look());

        // The first call does not look again after that.
        tokio::time::advance(STALL).await;
        assert!(two.may_look() && three.may_look());
        line.wake();
        assert!(woken(&two).await && woken(&three).await);
        // Now it does.
        assert!(one.may_look() && !two.may_look());

        assert!(!woken(&two).await);
        drop(one);
        assert!(woken(&two).await && !woken(&three).await);
        assert!(two.may_look() && !three.may_look());
        drop((two, three));
        assert!(line.is_empty());
    }
}
