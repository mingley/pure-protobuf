//! Opt-in admission observations. Only the scheduler writes the offer list.
//! Each admitted task can fill exactly one start time before its first RPC poll.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use serde::Serialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

use super::MAX_TRACE_OFFERS;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct OfferTrace {
    pub(super) limit: usize,
    pub(super) max_in_flight: usize,
    pub(super) omitted: u64,
    pub(super) offers: Vec<Offer>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Offer {
    pub(super) scheduled_ns: u64,
    pub(super) offered_ns: u64,
    pub(super) permits_before: usize,
    pub(super) admitted: bool,
    pub(super) task_start_ns: Option<u64>,
}

pub(super) struct Recorder {
    trace: OfferTrace,
    starts: Arc<[OnceLock<u64>]>,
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
            starts: (0..limit).map(|_| OnceLock::new()).collect(),
        }
    }

    pub(super) fn admit(
        &mut self,
        start: Instant,
        scheduled_ns: u64,
        gate: &Arc<Semaphore>,
    ) -> (
        Result<OwnedSemaphorePermit, TryAcquireError>,
        impl FnOnce(Instant) + use<>,
    ) {
        let index = self.trace.offers.len();
        let sample = (index < self.trace.limit)
            .then(|| (start.elapsed().as_nanos() as u64, gate.available_permits()));
        // A task can release a permit between the snapshot and the attempt.
        // Only the attempt determines admission.
        let permit = gate.clone().try_acquire_owned();
        let starts = sample.map(|(offered_ns, permits_before)| {
            self.trace.offers.push(Offer {
                scheduled_ns,
                offered_ns,
                permits_before,
                admitted: permit.is_ok(),
                task_start_ns: None,
            });
            self.starts.clone()
        });
        (permit, move |actual| {
            if let Some(starts) = starts {
                let _ = starts[index].set(actual.duration_since(start).as_nanos() as u64);
            }
        })
    }

    pub(super) fn finish(mut self, offered: u64) -> OfferTrace {
        self.trace.omitted = offered - self.trace.offers.len() as u64;
        for (offer, start) in self.trace.offers.iter_mut().zip(self.starts.iter()) {
            offer.task_start_ns = start.get().copied();
        }
        self.trace
    }
}
