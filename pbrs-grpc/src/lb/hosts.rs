//! The endpoints that sessions can stay on (A55 `xds_override_host`).
//!
//! `priority` keeps one [`Hosts`] beside its children. A call that belongs to
//! a session goes to the session's endpoint while the control plane allows
//! it, and every other call to the endpoint that the child policy picks. An
//! endpoint that is draining is known here only, so no child picks it.

use super::backoff::DialBackoffs;
use crate::resolver::{ResolvedAddress, ResolvedEndpoint, SessionRole};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::Arc;
use tokio::time::Instant;

#[derive(Debug, PartialEq)]
pub(super) struct Host {
    /// The address that connections go by.
    pub(super) address: ResolvedAddress,
    /// Every address, in the form a session cookie has.
    pub(super) text: Arc<str>,
    child: String,
    role: SessionRole,
}

impl Host {
    /// The child policy does not know this endpoint.
    pub(super) fn is_draining(&self) -> bool {
        self.role == SessionRole::Draining
    }
}

/// Empty unless the control plane configured sessions.
#[derive(Debug)]
pub(super) struct Hosts {
    /// By each address of an endpoint.
    by_address: HashMap<ResolvedAddress, Arc<Host>>,
    backoffs: DialBackoffs<ResolvedAddress>,
}

impl Hosts {
    pub(super) fn new() -> Self {
        Self {
            by_address: HashMap::new(),
            backoffs: DialBackoffs::new(),
        }
    }

    /// Learn the endpoints, and leave those that children may see.
    pub(super) fn take(&mut self, membership: &mut BTreeMap<String, Vec<ResolvedEndpoint>>) {
        self.by_address.clear();
        for (child, endpoints) in membership {
            for endpoint in endpoints.iter_mut() {
                let role = endpoint.session;
                if role == SessionRole::None {
                    continue;
                }
                // A child has no use for the role, nor for news of it.
                if role != SessionRole::Draining {
                    endpoint.session = SessionRole::None;
                }
                let host = Arc::new(Host {
                    address: endpoint.address.clone(),
                    text: text(endpoint),
                    child: child.clone(),
                    role,
                });
                for address in std::iter::once(&endpoint.address).chain(&endpoint.alternates) {
                    self.by_address
                        .entry(address.clone())
                        .or_insert_with(|| Arc::clone(&host));
                }
            }
            endpoints.retain(|endpoint| endpoint.session != SessionRole::Draining);
        }
        let known = &self.by_address;
        self.backoffs.retain(|address| known.contains_key(address));
    }

    /// The first of `wanted` that a session may use now.
    pub(super) fn find(&self, wanted: &[ResolvedAddress], child: &str) -> Option<Arc<Host>> {
        if wanted.is_empty() {
            return None;
        }
        let now = Instant::now();
        wanted
            .iter()
            .filter_map(|address| self.by_address.get(address))
            .find(|host| {
                host.child == child
                    && host.role != SessionRole::Closed
                    && self.backoffs.ready(&host.address, now)
            })
            .cloned()
    }

    pub(super) fn get(&self, address: &ResolvedAddress) -> Option<&Arc<Host>> {
        self.by_address.get(address)
    }

    pub(super) fn dialed(&mut self, address: &ResolvedAddress, connected: bool) {
        if connected {
            self.backoffs.clear(address);
        } else if self.by_address.contains_key(address) {
            self.backoffs.failed(address);
        }
    }
}

fn text(endpoint: &ResolvedEndpoint) -> Arc<str> {
    let mut out = String::new();
    for address in std::iter::once(&endpoint.address).chain(&endpoint.alternates) {
        if let ResolvedAddress::Tcp(address) = address {
            let comma = if out.is_empty() { "" } else { "," };
            // Writing to a string cannot fail.
            write!(out, "{comma}{address}").ok();
        }
    }
    out.into()
}
