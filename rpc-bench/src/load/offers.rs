//! Opt-in timing for the first N offers and rejection totals for the full run.
//! Only the scheduler writes the list. Each traced task fills its own slot.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use serde::Serialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

use super::{MAX_TRACE_OFFERS, RpcCallError};

#[derive(Debug, Clone, Serialize)]
pub(crate) struct OfferTrace {
    pub(super) limit: usize,
    pub(super) max_in_flight: usize,
    pub(super) omitted: u64,
    pub(super) offers: Vec<Offer>,
    /// Includes rejections after the detailed prefix.
    pub(super) rejections: Rejections,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) first_overflow: Option<super::overflow::FirstOverflow>,
}

/// Group a failed permit check by the most recent successful one. Since
/// there is only one scheduler, all slots must have stayed occupied between
/// that acquisition and this rejection, even if tasks ran out of order.
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct Rejections {
    pub(super) full_at_due: Dispatch,
    pub(super) admitted_after_due: Dispatch,
    pub(super) admission_overlapped_due: Dispatch,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct Dispatch {
    pub(super) none_started: u64,
    pub(super) some_started: u64,
    pub(super) all_started: u64,
    pub(super) concurrent_start: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    Success,
    Error,
    Timeout,
    Rejected,
    Unfinished,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Offer {
    pub(super) scheduled_ns: u64,
    pub(super) offered_ns: u64,
    pub(super) permits_before: usize,
    pub(super) admitted: bool,
    pub(super) task_start_ns: Option<u64>,
    pub(super) task_finish_ns: Option<u64>,
    pub(super) outcome: Outcome,
}

#[derive(Default)]
struct Times {
    start: OnceLock<u64>,
    finish: OnceLock<(u64, Outcome)>,
}

struct Observations {
    started: AtomicU64,
    times: Box<[Times]>,
}

pub(super) struct Recorder {
    trace: OfferTrace,
    observations: Arc<Observations>,
    pub(super) admitted: u64,
    pub(super) last_offer_ns: u64,
    pub(super) last_admission: (u64, u64),
}

// The ordinary load path uses the zero-sized observer. Traced tasks
// beyond the prefix count starts without retaining per-offer samples.
pub(super) trait TaskObserver {
    fn started(&self, _at: Instant) {}
    fn finished(&self, _at: Option<Instant>, _result: &Result<(), RpcCallError>) {}
}

impl TaskObserver for () {}

struct Task {
    observations: Arc<Observations>,
    index: usize,
    origin: Instant,
}

impl TaskObserver for Option<Task> {
    fn started(&self, at: Instant) {
        if let Some(task) = self {
            task.observations.started.fetch_add(1, Ordering::SeqCst);
            if let Some(slot) = task.observations.times.get(task.index) {
                let _ = slot
                    .start
                    .set(at.duration_since(task.origin).as_nanos() as u64);
            }
        }
    }

    fn finished(&self, at: Option<Instant>, result: &Result<(), RpcCallError>) {
        if let Some(task) = self {
            let Some(slot) = task.observations.times.get(task.index) else {
                return;
            };
            // Reuse the histogram timestamp before timeout clamping. Only
            // aggregate-only callers lack that sample.
            let at = at.unwrap_or_else(Instant::now);
            let outcome = match result {
                Ok(()) => Outcome::Success,
                Err(RpcCallError::Timeout) => Outcome::Timeout,
                Err(_) => Outcome::Error,
            };
            let _ = slot
                .finish
                .set((at.duration_since(task.origin).as_nanos() as u64, outcome));
        }
    }
}

impl Recorder {
    pub(super) fn new(limit: usize, max_in_flight: usize) -> Self {
        assert!((1..=MAX_TRACE_OFFERS).contains(&limit));
        Self {
            trace: OfferTrace {
                limit,
                max_in_flight,
                omitted: 0,
                offers: Vec::with_capacity(limit),
                rejections: Rejections::default(),
                first_overflow: None,
            },
            observations: Arc::new(Observations {
                started: AtomicU64::new(0),
                times: (0..limit).map(|_| Times::default()).collect(),
            }),
            admitted: 0,
            last_offer_ns: 0,
            last_admission: (0, 0),
        }
    }

    pub(super) fn admit(
        &mut self,
        start: Instant,
        scheduled_ns: u64,
        gate: &Arc<Semaphore>,
    ) -> (
        Result<OwnedSemaphorePermit, TryAcquireError>,
        impl TaskObserver + use<>,
    ) {
        let index = self.trace.offers.len();
        let permits_before = (index < self.trace.limit).then(|| gate.available_permits());
        let started = self.observations.started.load(Ordering::SeqCst);
        let offered_ns = start.elapsed().as_nanos() as u64;
        // A task can release a permit between the snapshot and the attempt.
        // Only the attempt determines admission.
        let permit = gate.clone().try_acquire_owned();
        self.last_offer_ns = offered_ns;
        if permit.is_ok() {
            self.last_admission = (offered_ns, start.elapsed().as_nanos() as u64);
            self.admitted += 1;
        } else {
            let now_started = self.observations.started.load(Ordering::SeqCst);
            self.record_rejection(scheduled_ns, started, now_started);
        }
        if let Some(permits_before) = permits_before {
            self.trace.offers.push(Offer {
                scheduled_ns,
                offered_ns,
                permits_before,
                admitted: permit.is_ok(),
                task_start_ns: None,
                task_finish_ns: None,
                outcome: if permit.is_ok() {
                    Outcome::Unfinished
                } else {
                    Outcome::Rejected
                },
            });
        }
        let observer = permit.is_ok().then(|| Task {
            observations: self.observations.clone(),
            index,
            origin: start,
        });
        (permit, observer)
    }

    fn record_rejection(&mut self, scheduled_ns: u64, started: u64, now_started: u64) {
        let (before, after) = self.last_admission;
        let stats = &mut self.trace.rejections;
        let slots = if after < scheduled_ns {
            &mut stats.full_at_due
        } else if before > scheduled_ns {
            &mut stats.admitted_after_due
        } else {
            &mut stats.admission_overlapped_due
        };
        // Every released permit has already crossed the start marker.
        // Task cancellation before first poll happens only during drain.
        if started != now_started {
            slots.concurrent_start += 1;
        } else if started == self.admitted {
            slots.all_started += 1;
        } else if self.admitted - started == self.trace.max_in_flight as u64 {
            slots.none_started += 1;
        } else {
            slots.some_started += 1;
        }
    }

    pub(super) fn finish(mut self, offered: u64) -> OfferTrace {
        self.trace.omitted = offered - self.trace.offers.len() as u64;
        for (offer, times) in self
            .trace
            .offers
            .iter_mut()
            .zip(self.observations.times.iter())
        {
            offer.task_start_ns = times.start.get().copied();
            if let Some(&(at, outcome)) = times.finish.get() {
                offer.task_finish_ns = Some(at);
                offer.outcome = outcome;
            }
        }
        self.trace
    }
}
