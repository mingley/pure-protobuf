//! wrr_locality: weighted choice between localities (A28, A52).
//!
//! Endpoints arrive grouped by locality ([`ResolvedEndpoint::path`]).
//! Each locality runs its own child policy, and a pick chooses a locality
//! at random in proportion to its weight. A locality with no usable
//! endpoint gives up its share to the others. Weights travel with the
//! endpoints, so a control plane can shift traffic without replacing the
//! policy or its connections.

#![allow(
    clippy::disallowed_types,
    reason = "short synchronous sections around an Arc clone or swap; never held across await"
)]

use super::{
    HealthSignal, LbPolicy, LbPolicyFactory, LrTrack, Pick, Readiness, Selection, SharedRng,
    is_policy_registered, register_lb_policy_factory,
};
use crate::resolver::{ResolvedAddress, ResolvedEndpoint};
use crate::service_config::{LbPolicyConfig, WrrLocalityConfig};
use crate::status::Status;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, RwLock};
use tokio::sync::{Mutex, watch};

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

/// Locality-weighted policy state shared by a channel's picks.
#[derive(Debug)]
pub struct WrrLocality {
    child: LbPolicyConfig,
    current: RwLock<Arc<Localities>>,
    rng: SharedRng,
    /// Serializes updates. Picks do not take it.
    updating: Mutex<()>,
    changed: watch::Receiver<u64>,
    bump: watch::Sender<u64>,
}

impl WrrLocality {
    /// Build from parsed config. Fails when the child list selects no
    /// registered policy.
    pub fn with_config(config: &WrrLocalityConfig) -> Result<Arc<Self>, Status> {
        let child = config
            .child_policy
            .iter()
            .find(|entry| is_policy_registered(entry.name()))
            .cloned()
            .ok_or_else(|| {
                Status::invalid_argument(
                    "wrr_locality_experimental.childPolicy lists no registered policy",
                )
            })?;
        // Surface a bad child now. Localities create theirs later.
        super::instantiate(&child)?;
        let (bump, changed) = watch::channel(0);
        Ok(Arc::new(Self {
            child,
            current: RwLock::new(Arc::default()),
            rng: SharedRng::seed(),
            updating: Mutex::new(()),
            changed,
            bump,
        }))
    }

    /// Reconcile a flat address list as one unnamed locality.
    pub async fn update(&self, addresses: Vec<ResolvedAddress>) {
        self.update_endpoints(addresses.into_iter().map(ResolvedEndpoint::new).collect())
            .await;
    }

    /// Reconcile grouped endpoints. A locality keeps its child policy while
    /// any of its endpoints remain. Zero-weight localities get no traffic.
    pub async fn update_endpoints(&self, endpoints: Vec<ResolvedEndpoint>) {
        let _guard = self.updating.lock().await;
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
            for endpoint in &endpoints {
                next.owner.insert(endpoint.address.clone(), index);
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
        self.wake();
    }

    fn snapshot(&self) -> Arc<Localities> {
        Arc::clone(&self.current.read().unwrap_or_else(|e| e.into_inner()))
    }

    fn wake(&self) {
        self.bump
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    fn owner(&self, addr: &ResolvedAddress) -> Option<LbPolicy> {
        let current = self.snapshot();
        let index = *current.owner.get(addr)?;
        current
            .list
            .get(index)
            .map(|locality| locality.policy.clone())
    }

    /// Pick a locality by weight, then an endpoint inside it.
    pub(super) async fn pick_tracked(
        &self,
        hash: Option<u64>,
        mut selection: Option<&mut Selection>,
    ) -> Pick {
        let current = self.snapshot();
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

    /// READY if any locality is, then CONNECTING, then TRANSIENT_FAILURE.
    pub(crate) async fn readiness(&self) -> Readiness {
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
    pub async fn note_success(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_success(addr)).await;
        }
    }

    /// Record a failed dial through the owning locality. Wakes waiters.
    pub async fn note_failure(&self, addr: &ResolvedAddress, status: Status) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_failure(addr, status)).await;
            self.wake();
        }
    }

    /// Health Watch started.
    pub async fn note_health_pending(&self, addr: &ResolvedAddress) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.note_health_pending(addr)).await,
            None => false,
        }
    }

    /// Health Watch ended. Wakes waiters.
    pub async fn note_health_gone(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_health_gone(addr)).await;
            self.wake();
        }
    }

    /// Health report. Wakes waiters.
    pub async fn note_health(&self, addr: &ResolvedAddress, signal: HealthSignal) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_health(addr, signal)).await;
            self.wake();
        }
    }

    /// Last reported health through the owning locality.
    pub async fn health_of(&self, addr: &ResolvedAddress) -> Option<HealthSignal> {
        Box::pin(self.owner(addr)?.health_of(addr)).await
    }

    /// ORCA report through the owning locality.
    pub async fn note_orca_report(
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
    pub async fn wants_oob(&self) -> Option<std::time::Duration> {
        let current = self.snapshot();
        Box::pin(current.list.first()?.policy.wants_oob()).await
    }

    /// Claim the OOB pump slot through the owning locality.
    pub async fn note_oob_started(&self, addr: &ResolvedAddress) -> bool {
        match self.owner(addr) {
            Some(child) => Box::pin(child.note_oob_started(addr)).await,
            None => false,
        }
    }

    /// Release the OOB pump slot through the owning locality.
    pub async fn note_oob_gone(&self, addr: &ResolvedAddress) {
        if let Some(child) = self.owner(addr) {
            Box::pin(child.note_oob_gone(addr)).await;
        }
    }

    /// Request hash from the child config, if it hashes.
    pub fn request_hash(&self, md: &crate::Metadata) -> Option<u64> {
        super::ring_hash::hash_metadata_header(self.child.first_hash_header()?, md)
    }

    /// Least-request tracking through the owning locality.
    pub async fn track_start(&self, addr: &ResolvedAddress) -> LrTrack {
        match self.owner(addr) {
            Some(child) => Box::pin(child.track_start(addr)).await,
            None => LrTrack::empty(),
        }
    }

    /// Completed-call outcome through the owning locality.
    pub fn note_call_status(&self, addr: &ResolvedAddress, status: &Status) {
        if let Some(child) = self.owner(addr) {
            child.note_call_status(addr, status);
        }
    }

    /// Movement notifications: updates, failures and health reports.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.clone()
    }
}

/// Factory for the `wrr_locality_experimental` policy name.
#[derive(Debug, Default)]
pub struct WrrLocalityFactory;

impl LbPolicyFactory for WrrLocalityFactory {
    fn name(&self) -> &str {
        "wrr_locality_experimental"
    }
}

/// Register the policy name once.
pub(crate) fn ensure_registered() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        register_lb_policy_factory(Arc::new(WrrLocalityFactory));
    });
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

    fn policy() -> Arc<WrrLocality> {
        super::super::ensure_round_robin_registered();
        WrrLocality::with_config(&WrrLocalityConfig {
            child_policy: vec![LbPolicyConfig::RoundRobin],
        })
        .expect("builds")
    }

    async fn count(policy: &WrrLocality, addr: &ResolvedAddress, picks: usize) -> usize {
        let mut hits = 0;
        for _ in 0..picks {
            match policy.pick_tracked(None, None).await {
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
        assert!(matches!(
            policy.pick_tracked(None, None).await,
            Pick::Fail(_)
        ));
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
}
