//! Per-endpoint connection backoff, shared by the address-based pickers.

use std::collections::HashMap;
use std::hash::Hash;
use tokio::time::Instant;

#[derive(Debug, Default)]
struct Failure {
    rounds: u32,
    until: Option<Instant>,
}

/// An expired delay permits another dial. Only a successful handshake
/// or removal from the resolver list resets the failure count.
#[derive(Debug)]
pub(super) struct DialBackoffs<K>(HashMap<K, Failure>);

impl<K: Clone + Eq + Hash> DialBackoffs<K> {
    pub(super) fn new() -> Self {
        Self(HashMap::new())
    }

    pub(super) fn retain(&mut self, mut active: impl FnMut(&K) -> bool) {
        self.0.retain(|key, _| active(key));
    }

    pub(super) fn clear(&mut self, key: &K) -> bool {
        self.0.remove(key).is_some()
    }

    pub(super) fn failed(&mut self, key: &K) {
        let failure = self.0.entry(key.clone()).or_default();
        failure.until = Some(Instant::now() + super::transient_backoff(failure.rounds));
        failure.rounds = failure.rounds.saturating_add(1);
    }

    pub(super) fn ready(&self, key: &K, now: Instant) -> bool {
        self.0
            .get(key)
            .and_then(|failure| failure.until)
            .is_none_or(|until| until <= now)
    }

    /// A cached scheduler needs a single callback per newly eligible key
    /// and the earliest time its ready set can change again.
    pub(super) fn next_retry(
        &mut self,
        now: Instant,
        mut expired: impl FnMut(&K),
    ) -> Option<Instant> {
        self.0
            .iter_mut()
            .filter_map(|(key, failure)| {
                let until = failure.until?;
                if until > now {
                    return Some(until);
                }
                failure.until = None;
                expired(key);
                None
            })
            .min()
    }
}
