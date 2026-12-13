//! Opt-in observations for the first N offers. Only the scheduler writes the
//! list. Each admitted task fills its own slot, even if tasks finish out of order.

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

pub(super) struct Recorder {
    trace: OfferTrace,
    times: Arc<[Times]>,
}

// The ordinary load path uses the zero-sized observer. Only a traced task
// keeps a slot across the await. A drain abort can leave just the start.
pub(super) trait TaskObserver {
    fn started(&self, _at: Instant) {}
    fn finished(&self, _at: Option<Instant>, _result: &Result<(), RpcCallError>) {}
}

impl TaskObserver for () {}

struct Task {
    times: Arc<[Times]>,
    index: usize,
    origin: Instant,
}

impl TaskObserver for Option<Task> {
    fn started(&self, at: Instant) {
        if let Some(task) = self {
            let _ = task.times[task.index]
                .start
                .set(at.duration_since(task.origin).as_nanos() as u64);
        }
    }

    fn finished(&self, at: Option<Instant>, result: &Result<(), RpcCallError>) {
        if let Some(task) = self {
            // Reuse the histogram timestamp before timeout clamping. Only
            // aggregate-only callers lack that sample.
            let at = at.unwrap_or_else(Instant::now);
            let outcome = match result {
                Ok(()) => Outcome::Success,
                Err(RpcCallError::Timeout) => Outcome::Timeout,
                Err(_) => Outcome::Error,
            };
            let _ = task.times[task.index]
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
            },
            times: (0..limit).map(|_| Times::default()).collect(),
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
        let sample = (index < self.trace.limit)
            .then(|| (start.elapsed().as_nanos() as u64, gate.available_permits()));
        // A task can release a permit between the snapshot and the attempt.
        // Only the attempt determines admission.
        let permit = gate.clone().try_acquire_owned();
        let observer = sample.and_then(|(offered_ns, permits_before)| {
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
            permit.is_ok().then(|| Task {
                times: self.times.clone(),
                index,
                origin: start,
            })
        });
        (permit, observer)
    }

    pub(super) fn finish(mut self, offered: u64) -> OfferTrace {
        self.trace.omitted = offered - self.trace.offers.len() as u64;
        for (offer, times) in self.trace.offers.iter_mut().zip(self.times.iter()) {
            offer.task_start_ns = times.start.get().copied();
            if let Some(&(at, outcome)) = times.finish.get() {
                offer.task_finish_ns = Some(at);
                offer.outcome = outcome;
            }
        }
        self.trace
    }
}
