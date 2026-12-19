//! Capture the holders of the last available permits at the first rejection.
//! A single scheduler assigns slots. A released slot retains its history
//! until the next successful acquisition reuses it. At a failed acquisition
//! the semaphore is full, so every slot belongs to a live call. From then
//! on we stop reusing slots and let those calls record their final events.

#![expect(
    clippy::disallowed_types,
    reason = "bounded slot updates are synchronous and never hold a lock across an await"
)]

use super::offers::{Recorder, TaskObserver};
use super::{FirstResponseSamples, MAX_TRACE_OFFERS, Mutex, RpcCallError};
use serde::Serialize;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

#[derive(Debug, Clone, Serialize)]
pub(super) struct FirstOverflow {
    offer_index: u64,
    scheduled_ns: u64,
    offered_ns: u64,
    checked_ns: u64,
    holders: Vec<Holder>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Holder {
    offer_index: u64,
    scheduled_ns: u64,
    offered_ns: u64,
    admitted_ns: u64,
    task_start_ns: Option<u64>,
    first_reply_ns: Option<u64>,
    task_finish_ns: Option<u64>,
    permit_released_ns: Option<u64>,
}

struct Pool {
    slots: Vec<Holder>,
    free: Vec<usize>,
}

#[derive(Clone)]
struct Slot {
    pool: Arc<Mutex<Pool>>,
    index: usize,
    origin: Instant,
}

pub(super) struct Permit {
    raw: Option<OwnedSemaphorePermit>,
    pub(super) replies: FirstResponseSamples,
    tracking: Option<(Slot, FirstResponseSamples)>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let Some((slot, summary)) = &self.tracking else {
            return;
        };
        // A first reply is recorded once, only after validation. Forward the
        // original schedule-relative sample, including on timeout or abort.
        let reply = self.replies.0.lock().unwrap().pop();
        if let Some(ns) = reply {
            summary.0.lock().unwrap().push(ns);
        }
        // Serialize slot reuse with releasing the actual permit. This guard
        // is owned by the spawned future even before its first poll.
        let mut pool = slot.pool.lock().unwrap();
        drop(self.raw.take());
        let holder = &mut pool.slots[slot.index];
        holder.permit_released_ns = Some(slot.origin.elapsed().as_nanos() as u64);
        holder.first_reply_ns = reply.map(|ns| holder.scheduled_ns.saturating_add(ns));
        pool.free.push(slot.index);
    }
}

struct Observer<S>(S, Option<Slot>);

impl<S: TaskObserver> TaskObserver for Observer<S> {
    fn started(&self, at: Instant) {
        self.0.started(at);
        if let Some(slot) = &self.1 {
            slot.pool.lock().unwrap().slots[slot.index].task_start_ns =
                Some(at.duration_since(slot.origin).as_nanos() as u64);
        }
    }

    fn finished(&self, at: Option<Instant>, result: &Result<(), RpcCallError>) {
        self.0.finished(at, result);
        if let Some(slot) = &self.1 {
            slot.pool.lock().unwrap().slots[slot.index].task_finish_ns =
                at.map(|t| t.duration_since(slot.origin).as_nanos() as u64);
        }
    }
}

pub(super) struct Capture {
    pool: Arc<Mutex<Pool>>,
    replies: Vec<FirstResponseSamples>,
    summary: FirstResponseSamples,
    first: Option<FirstOverflow>,
}

impl Capture {
    pub(super) fn new(cap: usize, summary: FirstResponseSamples) -> Self {
        assert!((1..=MAX_TRACE_OFFERS).contains(&cap));
        Self {
            pool: Arc::new(Mutex::new(Pool {
                slots: vec![Holder::default(); cap],
                free: (0..cap).collect(),
            })),
            replies: (0..cap).map(|_| FirstResponseSamples::default()).collect(),
            summary,
            first: None,
        }
    }

    pub(super) fn admit(
        &mut self,
        trace: &mut Recorder,
        origin: Instant,
        due: u64,
        gate: &Arc<Semaphore>,
    ) -> (Result<Permit, TryAcquireError>, impl TaskObserver + use<>) {
        let (permit, observer) = trace.admit(origin, due, gate);
        let slot = if self.first.is_some() {
            None
        } else if permit.is_ok() {
            let mut pool = self.pool.lock().unwrap();
            let index = pool.free.pop().expect("acquired permit has a slot");
            pool.slots[index] = Holder {
                offer_index: trace.admitted - 1,
                scheduled_ns: due,
                offered_ns: trace.last_offer_ns,
                admitted_ns: trace.last_admission.1,
                ..Holder::default()
            };
            Some(Slot {
                pool: self.pool.clone(),
                index,
                origin,
            })
        } else {
            self.first = Some(FirstOverflow {
                offer_index: trace.admitted,
                scheduled_ns: due,
                offered_ns: trace.last_offer_ns,
                checked_ns: origin.elapsed().as_nanos() as u64,
                holders: Vec::new(),
            });
            None
        };
        let permit = permit.map(|raw| Permit {
            raw: Some(raw),
            replies: slot
                .as_ref()
                .map_or_else(|| self.summary.clone(), |s| self.replies[s.index].clone()),
            tracking: slot.clone().map(|s| (s, self.summary.clone())),
        });
        (permit, Observer(observer, slot))
    }

    pub(super) fn finish(self) -> Option<FirstOverflow> {
        let mut first = self.first?;
        first.holders = std::mem::take(&mut self.pool.lock().unwrap().slots);
        first.holders.sort_unstable_by_key(|h| h.offer_index);
        Some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{LoadConfig, LoadGenerator};
    use std::time::Duration;

    #[test]
    fn first_failure_freezes_slots_beyond_the_prefix_and_keeps_later_replies() {
        let summary = FirstResponseSamples::default();
        let mut capture = Capture::new(2, summary.clone());
        let mut trace = Recorder::new(1, 2);
        let gate = Arc::new(Semaphore::new(2));
        let origin = Instant::now() - Duration::from_millis(1);
        let mut admit = |due| capture.admit(&mut trace, origin, due, &gate);
        let reply = |permit: &Permit, due| {
            let timestamp = origin.elapsed().as_nanos() as u64;
            permit
                .replies
                .clone()
                .record(Duration::from_nanos(timestamp - due));
            timestamp
        };
        let (a, first) = admit(0);
        first.started(Instant::now());
        let a_at = reply(a.as_ref().unwrap(), 0);
        let (b, second) = admit(1);
        second.started(Instant::now());
        let b_at = reply(b.as_ref().unwrap(), 1);
        drop(a);

        let (c, third) = admit(2);
        assert!(admit(3).0.is_err());
        second.finished(Some(Instant::now()), &Ok(()));
        drop(b);
        let (d, fourth) = admit(4);
        fourth.started(Instant::now());
        let d_at = reply(d.as_ref().unwrap(), 4);
        assert!(admit(5).0.is_err());
        drop(d);
        third.started(Instant::now());
        let c_at = reply(c.as_ref().unwrap(), 2);
        drop(c);

        let first = capture.finish().unwrap();
        assert_eq!(first.offer_index, 3);
        assert_eq!(first.holders.len(), 2);
        let [b, c] = first.holders.as_slice() else {
            unreachable!()
        };
        assert_eq!((b.offer_index, c.offer_index), (1, 2));
        assert_eq!(
            (b.first_reply_ns, c.first_reply_ns),
            (Some(b_at), Some(c_at))
        );
        assert!(b.task_start_ns.unwrap() <= first.offered_ns);
        assert!(c.task_start_ns.unwrap() >= first.checked_ns);
        assert!(b.permit_released_ns.unwrap() >= b.task_finish_ns.unwrap());
        assert!(c.permit_released_ns.unwrap() >= first.checked_ns);
        assert_eq!(
            summary.0.lock().unwrap().as_slice(),
            &[a_at, b_at - 1, d_at - 4, c_at - 2]
        );
    }

    #[tokio::test]
    async fn abort_returns_every_permit_without_fabricating_replies() {
        let mut generator = LoadGenerator::new(
            LoadConfig::open_constant(1e9, Duration::from_secs(1))
                .with_max_in_flight(128)
                .with_max_calls(512)
                .with_drain_timeout(Duration::ZERO),
        );
        generator.trace_offers = 1;
        generator.trace_overflow = true;
        generator.first_responses = Some(FirstResponseSamples::default());
        let record = generator
            .run_server_stream(|_| std::future::pending())
            .await
            .unwrap();
        assert_eq!((record.unfinished_calls, record.rejected_calls), (128, 384));
        let trace = record.offer_trace.unwrap();
        assert_eq!(trace.offers.len(), 1);
        let first = trace.first_overflow.unwrap();
        assert_eq!((first.offer_index, first.holders.len()), (128, 128));
        for (i, h) in first.holders.iter().enumerate() {
            assert_eq!(h.offer_index, i as u64);
            assert!(h.permit_released_ns.unwrap() >= first.checked_ns);
            assert!(h.task_finish_ns.is_none() && h.first_reply_ns.is_none());
        }
    }
}
