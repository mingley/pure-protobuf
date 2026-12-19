//! Bound speculative dials to one leader and one independent challenger.
//! A caller may park its partially polled future indefinitely. A second
//! attempt must still be able to make progress and wake the first.

use super::{ConnSlot, Status};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Notify, Semaphore, SemaphorePermit, TryAcquireError};

/// Shared only while a generation is trying to connect. Warm calls do
/// not allocate or subscribe.
pub(super) struct Dials {
    active: Semaphore,
    replaced: Notify,
}

type Attempt<'a, T> = (Result<T, Status>, Option<SemaphorePermit<'a>>);

impl ConnSlot {
    pub(super) fn advance(&mut self) {
        self.r#gen = self.r#gen.wrapping_add(1);
        if let Some(dials) = self.dials.take() {
            dials.active.close();
            dials.replaced.notify_waiters();
        }
    }
}

impl Dials {
    pub(super) async fn current(slot: &Mutex<ConnSlot>, generation: u64) -> Option<Arc<Self>> {
        let mut slot = slot.lock().await;
        if slot.r#gen != generation {
            return None;
        }
        let dials = slot.dials.get_or_insert_with(|| {
            Arc::new(Self {
                active: Semaphore::new(2),
                replaced: Notify::new(),
            })
        });
        Some(Arc::clone(dials))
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
        // admission must be visible via either the permit or this signal.
        let replaced = self.replaced.notified();
        let permit = match self.active.try_acquire() {
            Ok(permit) => permit,
            Err(TryAcquireError::Closed) => return None,
            Err(TryAcquireError::NoPermits) => {
                match tokio::time::timeout(limit, self.active.acquire()).await {
                    Ok(permit) => permit.ok()?,
                    Err(_) => {
                        return Some((
                            Err(Status::unavailable(
                                "timed out waiting for a connection attempt",
                            )),
                            None,
                        ));
                    }
                }
            }
        };
        tokio::select! {
            biased;
            () = replaced => None,
            result = dial => {
                let guard = result.is_ok().then_some(permit);
                Some((result, guard))
            }
        }
    }
}
