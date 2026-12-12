//! Scratch build only. Each invocation owns its path even when calls overlap.
use super::{CALLS, Value, json};
use std::collections::BTreeMap;
use std::future::poll_fn;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

#[derive(Default)]
pub(super) struct Traces {
    active: AtomicUsize,
    peak: AtomicUsize,
    paths: Mutex<BTreeMap<String, usize>>,
}

impl Traces {
    pub(super) async fn record<F: Future>(&self, future: F) -> (F::Output, usize) {
        self.peak
            .fetch_max(self.active.fetch_add(1, Relaxed) + 1, Relaxed);
        let mut path = Vec::new();
        let mut future = std::pin::pin!(future);
        let result = poll_fn(|cx| {
            let (result, reason, refill) =
                pbrs_grpc::copy_counts::waits::observe(|| future.as_mut().poll(cx));
            // Resuming from yield_now must reach the refill probe in the
            // next poll of this same invocation, even if it completes then.
            if path.last() == Some(&"yield") {
                *path.last_mut().unwrap() = match refill.expect("missing refill") {
                    true => "yield_filled",
                    false => "yield_empty",
                };
            } else {
                assert!(refill.is_none(), "unmatched refill");
            }
            if result.is_pending() {
                path.push(reason.unwrap_or("other"));
            } else {
                assert!(reason.is_none(), "inner wait masked by ready branch");
            }
            result
        })
        .await;
        self.active.fetch_sub(1, Relaxed);
        let count = path.len();
        let key = if path.is_empty() {
            "ready".to_owned()
        } else {
            path.join(" ")
        };
        *self.paths.lock().unwrap().entry(key).or_default() += 1;
        (result, count)
    }

    pub(super) fn report(&self, pending: usize) -> Value {
        let paths = self.paths.lock().unwrap();
        assert_eq!(self.active.load(Relaxed), 0);
        assert_eq!(paths.values().sum::<usize>(), CALLS);
        let waits: usize = paths
            .iter()
            .filter(|(s, _)| *s != "ready")
            .map(|(path, n)| path.split_whitespace().count() * n)
            .sum();
        assert_eq!(
            waits, pending,
            "inner waits must cover the outer pending polls"
        );
        json!({"peak": self.peak.load(Relaxed), "paths": *paths})
    }
}
