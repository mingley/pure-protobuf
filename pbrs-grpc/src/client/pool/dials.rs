//! Bound speculative dials to one leader and one independent challenger.
//! A caller may park its partially polled future indefinitely. A second
//! attempt must still be able to make progress and wake the first.
//!
//! Parked callers must not use up both places either. A dial whose task was
//! woken and then left unpolled for [`PARKED`] stops counting, so later
//! callers can take its place. A dial still waiting on the network has not
//! been woken and keeps counting.

#![expect(
    clippy::disallowed_types,
    reason = "wakers and Drop need a synchronous lock; no guard is held across an await"
)]

use super::{ConnSlot, Status};
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex as SyncMutex, MutexGuard};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

/// Dials that may run at once for one generation.
const PLACES: usize = 2;

/// How long a woken caller may leave its dial unpolled and keep its place.
/// A busy runtime can exceed this. The cost is one more concurrent dial.
const PARKED: Duration = Duration::from_millis(250);

/// Shared only while a generation is trying to connect. Warm calls do
/// not allocate or subscribe.
pub(super) struct Dials {
    active: SyncMutex<Active>,
    replaced: Notify,
    vacated: Notify,
}

#[derive(Default)]
struct Active {
    closed: bool,
    dials: Vec<Arc<Progress>>,
}

/// When a dial last became runnable, and who polls it.
#[derive(Default)]
struct Progress(SyncMutex<Runnable>);

#[derive(Default)]
struct Runnable {
    since: Option<Instant>,
    caller: Option<Waker>,
}

/// A place among the active dials, released on drop.
pub(super) struct Place<'a> {
    dials: &'a Dials,
    progress: Arc<Progress>,
}

type Attempt<'a, T> = (Result<T, Status>, Option<Place<'a>>);

fn lock<T>(mutex: &SyncMutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Progress {
    fn parked(&self) -> bool {
        lock(&self.0)
            .since
            .is_some_and(|since| since.elapsed() >= PARKED)
    }

    fn runnable(&self) {
        lock(&self.0).since.get_or_insert_with(Instant::now);
    }

    fn polled(&self, cx: &Context<'_>) {
        let mut state = lock(&self.0);
        state.since = None;
        let previous = match &state.caller {
            Some(caller) if caller.will_wake(cx.waker()) => None,
            _ => state.caller.replace(cx.waker().clone()),
        };
        // Dropping a waker can run foreign code.
        drop(state);
        drop(previous);
    }
}

impl Wake for Progress {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.runnable();
        let caller = lock(&self.0).caller.clone();
        if let Some(caller) = caller {
            caller.wake();
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        lock(&self.dials.active)
            .dials
            .retain(|dial| !Arc::ptr_eq(dial, &self.progress));
        self.dials.vacated.notify_one();
    }
}

impl ConnSlot {
    pub(super) fn advance(&mut self) {
        self.r#gen = self.r#gen.wrapping_add(1);
        if let Some(dials) = self.dials.take() {
            lock(&dials.active).closed = true;
            dials.replaced.notify_waiters();
        }
    }
}

/// Lock a slot without joining its queue. The queue hands the lock to its
/// oldest waiter even when that caller is parked, which would block every
/// other call on the slot. Only for slots whose lock is never held across
/// an await.
pub(super) async fn lock_direct(slot: &Mutex<ConnSlot>) -> tokio::sync::MutexGuard<'_, ConnSlot> {
    std::future::poll_fn(|cx| {
        if let Ok(slot) = slot.try_lock() {
            return Poll::Ready(slot);
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

impl Dials {
    pub(super) fn current(slot: &mut ConnSlot, generation: u64) -> Option<Arc<Self>> {
        if slot.r#gen != generation {
            return None;
        }
        let dials = slot.dials.get_or_insert_with(|| {
            Arc::new(Self {
                active: SyncMutex::default(),
                replaced: Notify::new(),
                vacated: Notify::new(),
            })
        });
        Some(Arc::clone(dials))
    }

    /// `Err` once the generation is over, `Ok(None)` while places are taken.
    fn admit(&self) -> Result<Option<Place<'_>>, ()> {
        let mut active = lock(&self.active);
        if active.closed {
            return Err(());
        }
        let running = active.dials.iter().filter(|dial| !dial.parked()).count();
        if running >= PLACES {
            return Ok(None);
        }
        let progress = Arc::<Progress>::default();
        active.dials.push(Arc::clone(&progress));
        Ok(Some(Place {
            dials: self,
            progress,
        }))
    }

    /// Wait for a place. A dial can park at any time without a signal, so
    /// recheck on an interval as well as after a release.
    async fn place(&self) -> Option<Place<'_>> {
        loop {
            let vacated = self.vacated.notified();
            match self.admit() {
                Err(()) => return None,
                Ok(Some(place)) => return Some(place),
                Ok(None) => {}
            }
            tokio::time::timeout(PARKED, vacated).await.ok();
        }
    }

    /// A generation change cancels both an outstanding handshake and
    /// a queued caller. A winning handshake keeps its place until the
    /// locked caller has installed it. A failed dial releases its place
    /// before any backoff.
    pub(super) async fn run<T>(
        &self,
        limit: Duration,
        dial: impl Future<Output = Result<T, Status>>,
    ) -> Option<Attempt<'_, T>> {
        // Subscribe before checking the closed bit. An install during
        // admission must be visible via either the place or this signal.
        let mut replaced = pin!(self.replaced.notified());
        let place = match self.admit() {
            Err(()) => return None,
            Ok(Some(place)) => place,
            Ok(None) => tokio::select! {
                biased;
                () = replaced.as_mut() => return None,
                place = tokio::time::timeout(limit, self.place()) => match place {
                    Ok(place) => place?,
                    Err(_) => {
                        return Some((
                            Err(Status::unavailable(
                                "timed out waiting for a connection attempt",
                            )),
                            None,
                        ));
                    }
                },
            },
        };
        let waker = Waker::from(Arc::clone(&place.progress));
        let mut dial = pin!(dial);
        let result = std::future::poll_fn(|cx| {
            place.progress.polled(cx);
            let mut cx = Context::from_waker(&waker);
            if replaced.as_mut().poll(&mut cx).is_ready() {
                return Poll::Ready(None);
            }
            dial.as_mut().poll(&mut cx).map(Some)
        })
        .await?;
        // The caller still has to install a connection, and can park first.
        place.progress.runnable();
        let place = result.is_ok().then_some(place);
        Some((result, place))
    }
}
