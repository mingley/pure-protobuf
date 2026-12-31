//! Numbers about the xDS clients of this process (A78).
//!
//! Each cache publishes its state after a change, which only its control
//! plane causes. Readers take the latest copy, so nothing here is on the path
//! of a request. Without the `otel` feature there is no reader and no copy.

use super::resource::Kind;
#[cfg(feature = "otel")]
use {
    super::lrs::Lock,
    std::collections::BTreeMap,
    std::sync::OnceLock,
    std::sync::atomic::{AtomicU64, Ordering},
};

/// The state of one cache.
#[derive(Default)]
#[cfg_attr(not(feature = "otel"), expect(dead_code, reason = "nothing reads it"))]
pub(super) struct State {
    /// Each server's URI and whether its stream works.
    pub(super) servers: Vec<(String, bool)>,
    /// The authority, cache state and type of each resource.
    pub(super) resources: Vec<(Option<String>, &'static str, Kind)>,
}

/// One cache's entry in the process-wide numbers.
pub(super) struct Client {
    #[cfg(feature = "otel")]
    id: u64,
    #[cfg(feature = "otel")]
    target: String,
}

#[cfg(not(feature = "otel"))]
#[expect(clippy::unused_self, reason = "same calls as with the feature")]
impl Client {
    pub(super) fn new(_: &str) -> Self {
        Self {}
    }

    pub(super) fn received(&self, _: &str, _: Kind, _: u64, _: u64) {}

    pub(super) fn failed(&self, _: &str) {}

    pub(super) fn publish(&self, _: impl FnOnce() -> State) {}
}

#[cfg(feature = "otel")]
#[derive(Default)]
struct Process {
    clients: BTreeMap<u64, (String, State)>,
    /// By target, server and type: resources accepted and refused. Totals
    /// outlive their clients, as counters must never go back.
    updates: BTreeMap<(String, String, &'static str), [u64; 2]>,
    /// By target and server.
    failures: BTreeMap<(String, String), u64>,
}

#[cfg(feature = "otel")]
fn process() -> &'static Lock<Process> {
    static PROCESS: OnceLock<Lock<Process>> = OnceLock::new();
    PROCESS.get_or_init(Lock::default)
}

/// The type as metrics name it.
#[cfg(feature = "otel")]
fn type_name(kind: Kind) -> &'static str {
    let url = kind.type_url();
    url.split_once('/').map_or(url, |(_, name)| name)
}

#[cfg(feature = "otel")]
impl Client {
    pub(super) fn new(target: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            target: target.to_owned(),
        }
    }

    /// `server` sent resources, of which some were refused.
    pub(super) fn received(&self, server: &str, kind: Kind, valid: u64, invalid: u64) {
        let key = (self.target.clone(), server.to_owned(), type_name(kind));
        process().with(|process| {
            let [accepted, refused] = process.updates.entry(key).or_default();
            *accepted += valid;
            *refused += invalid;
        });
    }

    /// `server` stopped working.
    pub(super) fn failed(&self, server: &str) {
        let key = (self.target.clone(), server.to_owned());
        process().with(|process| *process.failures.entry(key).or_default() += 1);
    }

    pub(super) fn publish(&self, state: impl FnOnce() -> State) {
        let state = (self.target.clone(), state());
        process().with(|process| process.clients.insert(self.id, state));
    }
}

#[cfg(feature = "otel")]
impl Drop for Client {
    fn drop(&mut self) {
        process().with(|process| process.clients.remove(&self.id));
    }
}

/// Visit the target, server and state of each stream. Clients of one target
/// share a value, which is false if any of them has a failing stream.
#[cfg(feature = "otel")]
pub(crate) fn each_connection(mut visit: impl FnMut(&str, &str, bool)) {
    process().with(|process| {
        let mut servers = BTreeMap::new();
        for (target, state) in process.clients.values() {
            for (server, works) in &state.servers {
                *servers.entry((target, server)).or_insert(true) &= works;
            }
        }
        for ((target, server), works) in servers {
            visit(target, server, works);
        }
    });
}

/// Visit the target, authority, cache state and type of cached resources,
/// with their number.
#[cfg(feature = "otel")]
pub(crate) fn each_resource(mut visit: impl FnMut([&str; 4], u64)) {
    process().with(|process| {
        let mut counts = BTreeMap::new();
        for (target, state) in process.clients.values() {
            for (authority, cached, kind) in &state.resources {
                let authority = authority.as_deref().unwrap_or("#old");
                let key = [target.as_str(), authority, cached, type_name(*kind)];
                *counts.entry(key).or_default() += 1;
            }
        }
        for (labels, count) in counts {
            visit(labels, count);
        }
    });
}

/// Visit the target, server and type of received resources, with how many
/// were accepted and refused.
#[cfg(feature = "otel")]
pub(crate) fn each_update(mut visit: impl FnMut([&str; 3], [u64; 2])) {
    process().with(|process| {
        for ((target, server, kind), counts) in &process.updates {
            visit([target, server, kind], *counts);
        }
    });
}

/// Visit the target and server of each failure count.
#[cfg(feature = "otel")]
pub(crate) fn each_failure(mut visit: impl FnMut([&str; 2], u64)) {
    process().with(|process| {
        for ((target, server), count) in &process.failures {
            visit([target, server], *count);
        }
    });
}
