//! Published snapshots: one normalized address list per generation.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

/// One dialable address from a resolver.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResolvedAddress {
    /// TCP address.
    Tcp(SocketAddr),
    /// Unix-domain socket path.
    Unix(PathBuf),
    /// Linux abstract-namespace name (without the leading NUL).
    UnixAbstract(Vec<u8>),
}

/// A named group of endpoints, such as a priority or a locality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointGroup {
    /// Name the policy at this level matches on.
    pub name: Arc<str>,
    /// Share of traffic relative to sibling groups. Policies that do not
    /// split by group weight ignore it.
    pub weight: u32,
}

/// An address plus what load balancers need to know about it.
///
/// Set [`Self::path`] to route endpoints through nested policies: the
/// outermost policy that groups endpoints reads the first group, its child
/// reads the next, and so on. `priority` picks its member by group name.
/// `outlier_detection` splits traffic between groups by weight.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedEndpoint {
    /// The address to dial first. Load balancers know the endpoint by it.
    pub address: ResolvedAddress,
    /// Other ways to reach the same backend, such as an IPv4 address next to
    /// an IPv6 one. A new connection tries them in order, each a little
    /// after the one before (A61), and the endpoint has one connection.
    pub alternates: Vec<ResolvedAddress>,
    /// Relative weight for `ring_hash` and shuffled `pick_first`.
    pub weight: u32,
    /// Groups from the outermost policy inward.
    pub path: Vec<EndpointGroup>,
    /// What `ring_hash` hashes instead of the address (A76). A backend that
    /// moves to another address keeps its place on the ring.
    pub hash_key: Option<Arc<str>>,
    #[cfg(feature = "xds")]
    pub(crate) session: SessionRole,
}

/// What session affinity makes of an endpoint (A55).
#[cfg(feature = "xds")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SessionRole {
    /// The control plane configured no sessions.
    #[default]
    None,
    /// Its sessions must move to another endpoint.
    Closed,
    Open,
    /// It takes the calls of its sessions and no others.
    Draining,
}

impl ResolvedEndpoint {
    /// An ungrouped endpoint with weight 1.
    #[must_use]
    pub fn new(address: ResolvedAddress) -> Self {
        Self {
            address,
            alternates: Vec::new(),
            weight: 1,
            path: Vec::new(),
            hash_key: None,
            #[cfg(feature = "xds")]
            session: SessionRole::None,
        }
    }

    /// Add another address of the same backend.
    #[must_use]
    pub fn with_alternate(mut self, address: ResolvedAddress) -> Self {
        self.alternates.push(address);
        self
    }

    /// Set the endpoint's own weight.
    #[must_use]
    pub fn with_weight(mut self, weight: u32) -> Self {
        self.weight = weight;
        self
    }

    /// Set what `ring_hash` hashes instead of the address.
    #[must_use]
    pub fn with_hash_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.hash_key = Some(key.into());
        self
    }

    /// Place the endpoint in a group nested below any already added.
    #[must_use]
    pub fn in_group(mut self, name: impl Into<Arc<str>>, weight: u32) -> Self {
        self.path.push(EndpointGroup {
            name: name.into(),
            weight,
        });
        self
    }

    /// Consume the outermost group before handing the endpoint to a child.
    pub(crate) fn enter_group(&mut self) -> Option<EndpointGroup> {
        (!self.path.is_empty()).then(|| self.path.remove(0))
    }
}

/// Preserve the difference between an address-only update, a failed
/// first choice, an absent choice and an explicitly selected `{}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfigUpdate {
    Unchanged,
    Invalid,
    UseDefault,
    Document(String),
}

/// A full resolution result: ordered, deduplicated addresses plus a
/// monotonic generation. A change to the addresses or service config
/// advances the generation. Identical answers leave connections alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    addresses: Vec<ResolvedAddress>,
    generation: u64,
    pub(crate) config: ConfigUpdate,
    /// Present only when a resolver supplied weights or groups.
    endpoints: Option<Vec<ResolvedEndpoint>>,
}

impl Resolution {
    /// Normalize `addresses` (deduplicate exact repeats, keep order).
    #[must_use]
    pub fn new(addresses: Vec<ResolvedAddress>, generation: u64) -> Self {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(addresses.len());
        for addr in addresses {
            if seen.insert(addr.clone()) {
                out.push(addr);
            }
        }
        Self {
            addresses: out,
            generation,
            config: ConfigUpdate::Unchanged,
            endpoints: None,
        }
    }

    /// Build from endpoints that carry weights or groups. An address that
    /// repeats keeps its first placement, since each address has one
    /// connection.
    #[must_use]
    pub fn from_endpoints(endpoints: Vec<ResolvedEndpoint>, generation: u64) -> Self {
        let mut seen = std::collections::HashSet::new();
        let endpoints: Vec<_> = endpoints
            .into_iter()
            .filter(|endpoint| seen.insert(endpoint.address.clone()))
            .collect();
        Self {
            addresses: endpoints.iter().map(|e| e.address.clone()).collect(),
            generation,
            config: ConfigUpdate::Unchanged,
            endpoints: Some(endpoints),
        }
    }

    /// Attach a resolver-delivered service-config document (raw JSON).
    #[must_use]
    pub fn with_service_config(self, json: Option<String>) -> Self {
        self.with_config(json.map_or(ConfigUpdate::Unchanged, ConfigUpdate::Document))
    }

    pub(crate) fn with_config(mut self, config: ConfigUpdate) -> Self {
        self.config = config;
        self
    }

    /// Authoritative empty result at `generation`: no address is
    /// eligible for new calls. Distinct from a lookup failure, which
    /// keeps serving the last snapshot inside the stale budget.
    /// Carries no service config.
    #[must_use]
    pub fn empty(generation: u64) -> Self {
        Self {
            addresses: Vec::new(),
            generation,
            config: ConfigUpdate::Unchanged,
            endpoints: None,
        }
    }

    /// Weighted, grouped endpoints from [`Self::from_endpoints`].
    #[must_use]
    pub fn endpoints(&self) -> Option<&[ResolvedEndpoint]> {
        self.endpoints.as_deref()
    }

    /// Whether load balancers would see the same endpoints in `other`.
    pub(crate) fn same_endpoints(&self, other: &Self) -> bool {
        self.addresses == other.addresses && self.endpoints == other.endpoints
    }

    /// Normalized addresses in resolver order.
    #[must_use]
    pub fn addresses(&self) -> &[ResolvedAddress] {
        &self.addresses
    }

    pub(crate) fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    /// Monotonic publication counter.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Resolver-delivered service-config JSON, if the resolver provides
    /// one (DNS TXT via A2). Consumers parse and adopt with A21
    /// fallback. The empty reset document represents a return to defaults.
    /// A channel can substitute its caller-supplied default at adoption.
    #[must_use]
    pub fn service_config(&self) -> Option<&str> {
        match &self.config {
            ConfigUpdate::Document(json) => Some(json),
            ConfigUpdate::UseDefault => Some("{}"),
            ConfigUpdate::Unchanged | ConfigUpdate::Invalid => None,
        }
    }

    /// Whether the DNS resolver rejected the first TXT choice before
    /// it had a JSON document to pass to the channel.
    #[must_use]
    pub fn invalid_service_config_choice(&self) -> bool {
        matches!(self.config, ConfigUpdate::Invalid)
    }

    /// Whether no address is eligible.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.addresses.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{Resolution, ResolvedAddress};
    use std::net::SocketAddr;

    fn tcp(s: &str) -> ResolvedAddress {
        ResolvedAddress::Tcp(s.parse::<SocketAddr>().expect("addr"))
    }

    #[test]
    fn dedupes_keeping_order() {
        let r = Resolution::new(
            vec![tcp("10.0.0.1:80"), tcp("10.0.0.2:80"), tcp("10.0.0.1:80")],
            3,
        );
        assert_eq!(r.addresses(), &[tcp("10.0.0.1:80"), tcp("10.0.0.2:80")]);
        assert_eq!(r.generation(), 3);
        assert!(!r.is_empty());
        assert!(Resolution::empty(4).is_empty());
    }
}
