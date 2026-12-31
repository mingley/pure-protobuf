//! Weighted choice between localities (A28, A52).
//!
//! Endpoints arrive grouped by locality ([`ResolvedEndpoint::path`]).
//! Each locality runs its own child policy, and a pick chooses a locality
//! at random in proportion to its weight. A locality with no usable
//! endpoint gives up its share to the others. Weights travel with the
//! endpoints, so a control plane can shift traffic without replacing the
//! policy or its connections.
//!
//! This is not a policy that a service config can name. It sits between
//! outlier detection and its child, where ungrouped endpoints form a single
//! locality and picks go straight to the child.

#![allow(
    clippy::disallowed_types,
    reason = "short synchronous sections around an Arc clone or swap; never held across await"
)]

use super::{HealthSignal, LbPolicy, LrTrack, Pick, Readiness, Selection, SharedRng};
use crate::resolver::{ResolvedAddress, ResolvedEndpoint};
use crate::service_config::LbPolicyConfig;
use crate::status::Status;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

/// One locality and its share of the traffic.
#[derive(Clone, Debug)]
struct Locality {
    name: Arc<str>,
    weight: u64,
    policy: LbPolicy,
}

/// Replaced as a whole on every update, so picks never see a partial list.
#[derive(Debug, Default)]
struct Localities {
    list: Vec<Locality>,
    total: u64,
    owner: HashMap<ResolvedAddress, usize>,
}

/// The child policies of one parent, one per locality.
#[derive(Debug)]
pub(super) struct LocalitySplit {
    child: LbPolicyConfig,
    current: RwLock<Arc<Localities>>,
    rng: SharedRng,
}

impl LocalitySplit {
    /// Fails when the child has no runtime.
    pub(super) fn new(child: LbPolicyConfig) -> Result<Self, Status> {
        let only = Locality {
            name: Arc::from(""),
            weight: 1,
            policy: super::instantiate(&child)?,
        };
        Ok(Self {
            child,
            current: RwLock::new(Arc::new(Localities {
                list: vec![only],
                total: 1,
                owner: HashMap::new(),
            })),
            rng: SharedRng::seed(),
        })
    }

    /// Reconcile grouped endpoints. A locality keeps its child policy while
    /// any of its endpoints remain. Zero-weight localities get no traffic.
    /// The parent serializes calls.
    pub(super) async fn update_endpoints(&self, endpoints: Vec<ResolvedEndpoint>) {
        let previous = self.snapshot();
        let mut groups: BTreeMap<Arc<str>, (u32, Vec<ResolvedEndpoint>)> = BTreeMap::new();
        for mut endpoint in endpoints {
            let (name, weight) = endpoint
                .enter_group()
                .map_or_else(|| (Arc::from(""), 1), |group| (group.name, group.weight));
            if weight == 0 {
                continue;
            }
            let entry = groups.entry(name).or_default();
            entry.0 = weight;
            entry.1.push(endpoint);
        }
        if groups.is_empty() {
            // The child reports the missing endpoints.
            groups.insert(Arc::from(""), (1, Vec::new()));
        }
        let split = groups.len() > 1;
        let mut next = Localities::default();
        for (name, (weight, endpoints)) in groups {
            let kept = previous.list.iter().find(|old| old.name == name);
            let policy = match kept {
                Some(old) => old.policy.clone(),
                None => match super::instantiate(&self.child) {
                    Ok(policy) => policy,
                    // `with_config` built this entry once already.
                    Err(_) => continue,
                },
            };
            let index = next.list.len();
            if split {
                for endpoint in &endpoints {
                    next.owner.insert(endpoint.address.clone(), index);
                }
            }
            Box::pin(policy.update_endpoints(endpoints)).await;
            next.total += u64::from(weight);
            next.list.push(Locality {
                name,
                weight: u64::from(weight),
                policy,
            });
        }
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(next);
    }

    fn snapshot(&self) -> Arc<Localities> {
        Arc::clone(&self.current.read().unwrap_or_else(|e| e.into_inner()))
    }

    fn owner(&self, addr: &ResolvedAddress) -> Option<LbPolicy> {
        let current = self.snapshot();
        if let [only] = current.list.as_slice() {
            return Some(only.policy.clone());
        }
        let index = *current.owner.get(addr)?;
        current
            .list
            .get(index)
            .map(|locality| locality.policy.clone())
    }

    /// Pick a locality by weight, then an endpoint inside it.
    pub(super) async fn pick(
        &self,
        hash: Option<u64>,
        mut selection: Option<&mut Selection<'_>>,
    ) -> Pick {
        let current = self.snapshot();
        if let [only] = current.list.as_slice() {
            return only.policy.pick_child(hash, selection).await;
        }
        let mut remaining = current.total;
        let mut tried = Vec::new();
        let mut waiting = false;
        let mut failure = None;
        while remaining > 0 {
            let mut ticket = self.rng.below(remaining);
            let chosen = current.list.iter().enumerate().find(|(index, locality)| {
                if tried.contains(index) {
                    return false;
                }
                if ticket < locality.weight {
                    return true;
                }
                ticket -= locality.weight;
                false
            });
            let Some((index, locality)) = chosen else {
                break;
            };
            match locality
                .policy
                .pick_child(hash, selection.as_deref_mut())
                .await
            {
                Pick::Use(addr) => return Pick::Use(addr),
                Pick::Wait => waiting = true,
                Pick::Fail(status) => failure = Some(status),
            }
            // Only a locality without a usable endpoint reaches this
            // allocation. Its weight goes to the localities left.
            tried.push(index);
            remaining -= locality.weight;
        }
        if waiting {
            return Pick::Wait;
        }
        Pick::Fail(failure.unwrap_or_else(|| Status::unavailable("no locality has endpoints")))
    }

    /// Prepare for a call to an address that a session asked for.
    #[cfg(feature = "xds")]
    pub(super) async fn claim(
        &self,
        addr: &ResolvedAddress,
        selection: &mut Selection<'_>,
    ) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.claim(addr, selection)).await,
            None => false,
        }
    }

    /// The connection to an address is gone.
    pub(super) async fn note_closed(&self, addr: &ResolvedAddress) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.note_closed(addr)).await,
            None => false,
        }
    }

    /// READY if any locality is, then CONNECTING, then TRANSIENT_FAILURE.
    pub(super) async fn readiness(&self) -> Readiness {
        let mut best = Readiness::TransientFailure;
        for locality in &self.snapshot().list {
            match locality.policy.readiness_direct().await {
                Readiness::Ready => return Readiness::Ready,
                Readiness::Connecting => best = Readiness::Connecting,
                Readiness::TransientFailure => {}
            }
        }
        best
    }

    /// Record a successful dial through the owning locality.
    pub(super) async fn note_success(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_success(addr)).await;
        }
    }

    /// Record a failed dial through the owning locality.
    pub(super) async fn note_failure(&self, addr: &ResolvedAddress, status: Status) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_failure(addr, status)).await;
        }
    }

    /// Health Watch started.
    pub(super) async fn note_health_pending(&self, addr: &ResolvedAddress) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.note_health_pending(addr)).await,
            None => false,
        }
    }

    /// Health Watch ended.
    pub(super) async fn note_health_gone(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_health_gone(addr)).await;
        }
    }

    /// Health report.
    pub(super) async fn note_health(&self, addr: &ResolvedAddress, signal: HealthSignal) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_health(addr, signal)).await;
        }
    }

    /// Last reported health through the owning locality.
    pub(super) async fn health_of(&self, addr: &ResolvedAddress) -> Option<HealthSignal> {
        Box::pin(self.owner(addr)?.health_of(addr)).await
    }

    /// ORCA report through the owning locality.
    pub(super) async fn note_orca_report(
        &self,
        addr: &ResolvedAddress,
        report: &crate::orca::OrcaLoadReport,
        oob: bool,
    ) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_orca_report(addr, report, oob)).await;
        }
    }

    /// OOB interval. Every locality runs the same child config.
    pub(super) async fn wants_oob(&self) -> Option<std::time::Duration> {
        let current = self.snapshot();
        Box::pin(current.list.first()?.policy.wants_oob()).await
    }

    /// Claim the OOB pump slot through the owning locality.
    pub(super) async fn note_oob_started(&self, addr: &ResolvedAddress) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.note_oob_started(addr)).await,
            None => false,
        }
    }

    /// Release the OOB pump slot through the owning locality.
    pub(super) async fn note_oob_gone(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_oob_gone(addr)).await;
        }
    }

    /// Request hash from the child config, if it hashes.
    pub(super) fn request_hash(&self, md: &crate::Metadata) -> Option<u64> {
        super::ring_hash::hash_metadata_header(self.child.first_hash_header()?, md)
    }

    /// Least-request tracking through the owning locality.
    pub(super) async fn track_start(&self, addr: &ResolvedAddress) -> LrTrack {
        match self.owner(addr) {
            Some(child) => Box::pin(child.track_start(addr)).await,
            None => LrTrack::empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcp(n: u8) -> ResolvedAddress {
        ResolvedAddress::Tcp(format!("10.0.0.{n}:80").parse().expect("addr"))
    }

    fn at(n: u8, locality: &str, weight: u32) -> ResolvedEndpoint {
        ResolvedEndpoint::new(tcp(n)).in_group(locality, weight)
    }

    fn policy() -> LocalitySplit {
        super::super::ensure_round_robin_registered();
        LocalitySplit::new(LbPolicyConfig::RoundRobin).expect("builds")
    }

    async fn count(policy: &LocalitySplit, addr: &ResolvedAddress, picks: usize) -> usize {
        let mut hits = 0;
        for _ in 0..picks {
            match policy.pick(None, None).await {
                Pick::Use(picked) => hits += usize::from(picked == *addr),
                other => panic!("no pick: {other:?}"),
            }
        }
        hits
    }

    #[tokio::test]
    async fn splits_picks_by_locality_weight() {
        let policy = policy();
        policy
            .update_endpoints(vec![at(1, "a", 3), at(2, "b", 1), at(3, "c", 0)])
            .await;
        let hits = count(&policy, &tcp(1), 4000).await;
        // 3/4 of 4000, six standard deviations either way.
        assert!((2835..=3165).contains(&hits), "{hits}");
        assert_eq!(count(&policy, &tcp(3), 200).await, 0);
    }

    #[tokio::test]
    async fn failed_locality_gives_up_its_share() {
        let policy = policy();
        policy
            .update_endpoints(vec![at(1, "a", 1000), at(2, "b", 1)])
            .await;
        policy
            .note_failure(&tcp(1), Status::unavailable("down"))
            .await;
        assert_eq!(count(&policy, &tcp(2), 50).await, 50);
        policy
            .note_failure(&tcp(2), Status::unavailable("also down"))
            .await;
        assert!(matches!(policy.pick(None, None).await, Pick::Fail(_)));
    }

    #[tokio::test]
    async fn weight_change_keeps_child_state() {
        let policy = policy();
        policy
            .update_endpoints(vec![at(1, "a", 1), at(2, "b", 1)])
            .await;
        policy
            .note_failure(&tcp(1), Status::unavailable("down"))
            .await;
        policy
            .update_endpoints(vec![at(1, "a", 9), at(2, "b", 1)])
            .await;
        // The backoff on the first endpoint survives the new weights.
        assert_eq!(count(&policy, &tcp(2), 50).await, 50);
        policy.update_endpoints(vec![at(2, "b", 1)]).await;
        policy
            .update_endpoints(vec![at(1, "a", 9), at(2, "b", 1)])
            .await;
        assert!(count(&policy, &tcp(1), 200).await > 0);
    }

    #[tokio::test]
    async fn ungrouped_endpoints_keep_one_child() {
        let policy = policy();
        let flat = |n| ResolvedEndpoint::new(tcp(n));
        policy.update_endpoints(vec![flat(1), flat(2)]).await;
        policy
            .note_failure(&tcp(1), Status::unavailable("down"))
            .await;
        policy
            .update_endpoints(vec![flat(1), flat(2), flat(3)])
            .await;
        assert_eq!(count(&policy, &tcp(1), 50).await, 0);
        policy.update_endpoints(Vec::new()).await;
        assert!(!matches!(policy.pick(None, None).await, Pick::Use(_)));
    }
}
