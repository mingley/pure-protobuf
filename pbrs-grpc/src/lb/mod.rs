//! LB policy registry and `loadBalancingConfig` selection (A24, CH-03).
//!
//! Policies register factories by name at initialization
//! ([`register_lb_policy_factory`]); [`select_lb_policy`] walks a
//! parsed document's `loadBalancingConfig` in preference order and
//! returns the first entry whose policy is registered. Unknown or
//! unregistered names are skipped, never fatal: an empty selection
//! means no listed policy is available. Concrete policies ship per
//! card: `pick_first` (FL-03/CH-04), `round_robin` (FL-04),
//! `weighted_round_robin` (CH-06), `ring_hash`, `least_request`,
//! `random_subsetting_experimental` (CH-07), `priority` and
//! `outlier_detection` (CH-08). [`LbPolicyFactory`] shows how to add one.

#![allow(
    clippy::disallowed_types,
    reason = "init-time factory registry; reads happen at selection, never across await"
)]

use crate::service_config::{LbPolicyConfig, ServiceConfig};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

mod backoff;
mod custom;
mod health;
#[cfg(feature = "xds")]
mod hosts;
mod least_request;
mod locality;
mod outlier;
mod pick_first;
mod priority;
mod ring_hash;
mod round_robin;
mod subset;
mod wrr;

pub use custom::{
    CustomPolicy, EndpointPicker, LoadBalancer, PickContext, PickOutcome, PickResult,
};
pub use health::{HealthSignal, disables_health_check, signal_for};
pub(crate) use least_request::ensure_registered as ensure_least_request_registered;
pub use least_request::{LeastRequest, LeastRequestFactory, LrTrack};
pub(crate) use outlier::ensure_registered as ensure_outlier_detection_registered;
pub use outlier::{
    OutlierDetection, OutlierDetectionFactory, OutlierMethodMetrics, OutlierMetrics, OutlierStats,
};
pub(crate) use pick_first::ensure_registered as ensure_pick_first_registered;
pub(crate) use pick_first::transient_backoff;
pub use pick_first::{Pick, PickFirst, PickFirstFactory, WeightedAddress};
pub(crate) use pick_first::{SharedRng, SplitMix64};
pub(crate) use priority::ensure_registered as ensure_priority_registered;
pub use priority::{Priority, PriorityFactory, PrioritySnapshot};
pub(crate) use ring_hash::ensure_registered as ensure_ring_hash_registered;
pub(crate) use ring_hash::xxh64;
pub use ring_hash::{RingHash, RingHashFactory};
pub(crate) use round_robin::ensure_registered as ensure_round_robin_registered;
pub(crate) use round_robin::{KeyedPick, KeyedRoundRobin};
pub use round_robin::{RoundRobin, RoundRobinFactory};
pub(crate) use subset::ensure_registered as ensure_random_subsetting_registered;
pub use subset::{RandomSubsetting, RandomSubsettingFactory};
pub(crate) use wrr::OobLease;
pub(crate) use wrr::ensure_registered as ensure_weighted_round_robin_registered;
pub use wrr::{WeightedRoundRobin, WeightedRoundRobinFactory, WrrStats};

/// Capture membership while the picker already owns the corresponding
/// policy lock. Dialing does not occupy least-request capacity.
#[derive(Default)]
pub(crate) struct Selection<'a> {
    /// The call, for policies outside this crate.
    request: Option<crate::client::pool::RequestMetadata<'a>>,
    least: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// If this endpoint cannot be reached, pick another for the same attempt.
    pub(crate) redial: bool,
    /// The hash of an endpoint to connect to for later calls (A76).
    pub(crate) warm: Option<std::num::NonZeroU64>,
    pub(crate) reports: CallReports,
}

impl<'a> Selection<'a> {
    pub(crate) fn new(request: Option<crate::client::pool::RequestMetadata<'a>>) -> Self {
        Self {
            request,
            ..Self::default()
        }
    }

    /// The session the call belongs to.
    #[cfg(feature = "xds")]
    fn session(&self) -> Option<&'a crate::xds::Affinity> {
        self.request?.session()
    }

    pub(crate) fn start(self) -> (LrTrack, CallReports) {
        (LrTrack::start(self.least), self.reports)
    }
}

#[derive(Default)]
pub(crate) struct CallReports {
    pub(crate) outlier: outlier::Outcome,
    weighted: Option<wrr::ReportTarget>,
    /// What a custom policy does when the call ends.
    finished: Option<custom::Finished>,
    /// Counts the call in reports to the xDS control plane.
    #[cfg(feature = "xds")]
    pub(crate) load: Option<crate::xds::CallLoad>,
    /// Metric labels for the endpoint, if the call is observed.
    #[cfg(feature = "xds")]
    pub(crate) place: Option<Arc<crate::metrics::Place>>,
}

impl CallReports {
    /// Whether the backend metrics in the trailers matter to anyone.
    pub(crate) fn wants_metrics(&self) -> bool {
        #[cfg(feature = "xds")]
        if self.load.as_ref().is_some_and(|load| load.wants_metrics()) {
            return true;
        }
        self.weighted.is_some() || self.finished.is_some()
    }

    pub(crate) async fn finish(&mut self, code: crate::Code, trailers: &crate::Metadata) {
        self.outlier.record(code);
        let report = self
            .wants_metrics()
            .then(|| crate::orca::report_from_trailers(trailers))
            .flatten();
        #[cfg(feature = "xds")]
        if let Some(load) = self.load.take() {
            load.finish(code == crate::Code::Ok, report.as_ref());
        }
        if let Some(finished) = self.finished.take() {
            finished.run(code, report.as_ref());
        }
        if let (Some(target), Some(report)) = (&self.weighted, &report) {
            target.record(report).await;
        }
    }

    pub(crate) fn take_oob(&mut self) -> Option<(std::time::Duration, OobLease)> {
        let period = self.weighted.as_ref()?.period()?;
        // OOB replaces per-call reporting even when another call owns the pump.
        Some((period, self.weighted.take()?.claim()?))
    }
}

/// A load balancing policy that the service config can select by name.
///
/// ```
/// use pbrs_grpc::Status;
/// use pbrs_grpc::lb::{
///     EndpointPicker, LbPolicyFactory, LoadBalancer, PickContext, PickResult,
///     register_lb_policy_factory,
/// };
/// use pbrs_grpc::resolver::ResolvedEndpoint;
/// use std::sync::Arc;
///
/// /// Sends the calls of one tenant to one backend while the set is stable.
/// struct ByTenant;
///
/// struct Tenants(usize);
///
/// impl EndpointPicker for Tenants {
///     fn pick(&self, call: &PickContext<'_>) -> PickResult {
///         let metadata = call.metadata();
///         let tenant = metadata.get("x-tenant").unwrap_or_default();
///         let sum: usize = tenant.bytes().map(usize::from).sum();
///         PickResult::endpoint(sum % self.0)
///     }
/// }
///
/// impl LoadBalancer for ByTenant {
///     fn picker(&self, endpoints: &[ResolvedEndpoint]) -> Box<dyn EndpointPicker> {
///         Box::new(Tenants(endpoints.len()))
///     }
/// }
///
/// impl LbPolicyFactory for ByTenant {
///     fn name(&self) -> &str {
///         "by_tenant"
///     }
///
///     fn build(&self, _options: &str) -> Option<Result<Arc<dyn LoadBalancer>, Status>> {
///         Some(Ok(Arc::new(ByTenant)))
///     }
/// }
///
/// register_lb_policy_factory(Arc::new(ByTenant));
/// // Then select it: {"loadBalancingConfig": [{"by_tenant": {}}]}
/// ```
pub trait LbPolicyFactory: Send + Sync + 'static {
    /// Policy name as it appears in `loadBalancingConfig`
    /// (`pick_first`, `round_robin`, …). A built-in name keeps its built-in
    /// policy.
    fn name(&self) -> &str;

    /// Create the policy from its options in the service config, as JSON.
    ///
    /// An error rejects the service config. This may run more often than the
    /// policy is used, to validate a config or for each part of a channel.
    /// The default, `None`, is for the policies built into this crate.
    fn build(&self, options: &str) -> Option<Result<Arc<dyn LoadBalancer>, crate::Status>> {
        let _ = options;
        None
    }
}

/// A selected policy: the winning entry plus its parsed config.
#[derive(Clone, Debug)]
pub struct SelectedPolicy {
    /// Registered policy name.
    pub name: String,
    /// The winning `loadBalancingConfig` entry.
    pub policy: LbPolicyConfig,
}

/// A running LB policy on a resolver-managed channel. Variants grow
/// as policies land; the pool dispatches acquire per variant
/// because connection shapes differ (one sticky slot versus one
/// subchannel per address).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum LbPolicy {
    /// One sticky connection with ordered failover.
    PickFirst(std::sync::Arc<PickFirst>),
    /// Rotation over ready endpoints.
    RoundRobin(std::sync::Arc<RoundRobin>),
    /// EDF scheduling over ORCA-weighted endpoints.
    WeightedRoundRobin(std::sync::Arc<WeightedRoundRobin>),
    /// Consistent hashing over endpoints.
    RingHash(std::sync::Arc<RingHash>),
    /// Least-loaded of sampled candidates.
    LeastRequest(std::sync::Arc<LeastRequest>),
    /// Rendezvous subsetting over a child policy.
    RandomSubsetting(std::sync::Arc<RandomSubsetting>),
    /// Failover across named child policies.
    Priority(std::sync::Arc<Priority>),
    /// Heuristic ejection over a child policy.
    OutlierDetection(std::sync::Arc<OutlierDetection>),
    /// A policy from outside this crate.
    Custom(std::sync::Arc<CustomPolicy>),
}

/// Child connectivity as the priority policy observes it (A56).
/// A56 has a fourth state, IDLE, but treats it identically to READY
/// in every rule (selection, timer cancel, timer-reset memory), and
/// our leaves have no demand-driven IDLE (the pool dials eagerly),
/// so usable children report READY and the collapse is exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    /// At least one usable address.
    Ready,
    /// Addresses exist but all await their first health report.
    Connecting,
    /// No usable address and nothing pending (backing off, unhealthy,
    /// or no addresses at all).
    TransientFailure,
}

/// Build a running policy from one config entry. Used for the
/// top-level selection and for wrapper children alike, so all paths
/// construct identical runtimes. Entries without a runtime in this
/// build (`Unknown`) fail; callers surface that as an invalid
/// selection.
pub(crate) fn instantiate(
    entry: &crate::service_config::LbPolicyConfig,
) -> Result<LbPolicy, crate::status::Status> {
    use crate::service_config::LbPolicyConfig;
    match entry {
        LbPolicyConfig::PickFirst {
            shuffle_address_list,
        } => Ok(LbPolicy::PickFirst(PickFirst::with_shuffle(
            *shuffle_address_list,
        ))),
        LbPolicyConfig::RoundRobin => Ok(LbPolicy::RoundRobin(RoundRobin::new())),
        LbPolicyConfig::WeightedRoundRobin(config) => Ok(LbPolicy::WeightedRoundRobin(
            WeightedRoundRobin::with_config(config.clone()),
        )),
        LbPolicyConfig::RingHash(config) => {
            Ok(LbPolicy::RingHash(RingHash::with_config(config.clone())))
        }
        LbPolicyConfig::LeastRequest(config) => Ok(LbPolicy::LeastRequest(
            LeastRequest::with_config(config.clone()),
        )),
        LbPolicyConfig::RandomSubsetting(config) => Ok(LbPolicy::RandomSubsetting(
            RandomSubsetting::with_config(config)?,
        )),
        LbPolicyConfig::Priority(config) => Ok(LbPolicy::Priority(Priority::with_config(config)?)),
        LbPolicyConfig::OutlierDetection(config) => Ok(LbPolicy::OutlierDetection(
            OutlierDetection::with_config(config)?,
        )),
        LbPolicyConfig::Custom(config) => match build_custom(&config.name, &config.options) {
            Some(balancer) => Ok(LbPolicy::Custom(CustomPolicy::new(&config.name, balancer?))),
            None => Err(crate::status::Status::invalid_argument(format!(
                "LB policy {:?} is no longer registered",
                config.name
            ))),
        },
        LbPolicyConfig::Unknown(name) => Err(crate::status::Status::invalid_argument(format!(
            "LB policy {name:?} has no runtime in this build"
        ))),
    }
}

impl LbPolicy {
    /// Reconcile endpoints that carry weights or groups. Policies that use
    /// neither see the addresses alone.
    pub async fn update_endpoints(&self, endpoints: Vec<crate::resolver::ResolvedEndpoint>) {
        match self {
            Self::PickFirst(policy) => {
                let weighted = endpoints.into_iter().map(|e| (e.address, e.weight));
                policy.update_weighted(weighted.collect()).await;
            }
            Self::RingHash(policy) => policy.update_endpoints(endpoints).await,
            Self::RandomSubsetting(policy) => policy.update_endpoints(endpoints).await,
            Self::Priority(policy) => policy.update_endpoints(endpoints).await,
            Self::OutlierDetection(policy) => policy.update_endpoints(endpoints).await,
            Self::Custom(policy) => policy.update_endpoints(endpoints).await,
            Self::RoundRobin(_) | Self::WeightedRoundRobin(_) | Self::LeastRequest(_) => {
                self.update(endpoints.into_iter().map(|e| e.address).collect())
                    .await;
            }
        }
    }

    /// Reconcile a resolver snapshot.
    pub(crate) async fn apply(&self, snapshot: &crate::resolver::Resolution) {
        match snapshot.endpoints() {
            Some(endpoints) => self.update_endpoints(endpoints.to_vec()).await,
            None => self.update(snapshot.addresses().to_vec()).await,
        }
    }

    /// Adopt a new config in place, keeping child policies that did not
    /// change. Returns `false` when the policy has to be replaced.
    pub(crate) async fn reconfigure(
        &self,
        config: &LbPolicyConfig,
        snapshot: &crate::resolver::Resolution,
    ) -> bool {
        match (self, config, snapshot.endpoints()) {
            // Only grouped endpoints name their priority. A flat list
            // depends on which priority is first.
            (Self::Priority(policy), LbPolicyConfig::Priority(config), Some(endpoints)) => policy
                .replace_config(config.clone(), Some(endpoints.to_vec()))
                .await
                .is_ok(),
            _ => false,
        }
    }

    /// Reconcile a new address list.
    pub async fn update(&self, addresses: Vec<crate::resolver::ResolvedAddress>) {
        match self {
            Self::PickFirst(policy) => policy.update(addresses).await,
            Self::RoundRobin(policy) => policy.update(addresses).await,
            Self::WeightedRoundRobin(policy) => policy.update(addresses).await,
            Self::RingHash(policy) => policy.update(addresses).await,
            Self::LeastRequest(policy) => policy.update(addresses).await,
            Self::RandomSubsetting(policy) => policy.update(addresses).await,
            Self::Priority(policy) => policy.update(addresses).await,
            Self::OutlierDetection(policy) => policy.update(addresses).await,
            Self::Custom(policy) => {
                let endpoints = addresses.into_iter();
                let endpoints = endpoints.map(crate::resolver::ResolvedEndpoint::new);
                policy.update_endpoints(endpoints.collect()).await;
            }
        }
    }

    /// Movement notifications: list updates and failures.
    #[must_use]
    pub fn watch(&self) -> tokio::sync::watch::Receiver<u64> {
        match self {
            Self::PickFirst(policy) => policy.watch(),
            Self::RoundRobin(policy) => policy.watch(),
            Self::WeightedRoundRobin(policy) => policy.watch(),
            Self::RingHash(policy) => policy.watch(),
            Self::LeastRequest(policy) => policy.watch(),
            Self::RandomSubsetting(policy) => policy.watch(),
            Self::Priority(policy) => policy.watch(),
            Self::OutlierDetection(policy) => policy.watch(),
            Self::Custom(policy) => policy.watch(),
        }
    }

    /// Record a Watch starting for a freshly dialed address.
    /// Returns whether this call newly marked the address.
    pub async fn note_health_pending(&self, addr: &crate::resolver::ResolvedAddress) -> bool {
        match self {
            Self::PickFirst(policy) => policy.note_health_pending(addr).await,
            Self::RoundRobin(policy) => policy.note_health_pending(addr).await,
            Self::WeightedRoundRobin(policy) => policy.note_health_pending(addr).await,
            Self::RingHash(policy) => policy.note_health_pending(addr).await,
            Self::LeastRequest(policy) => policy.note_health_pending(addr).await,
            Self::RandomSubsetting(policy) => policy.note_health_pending(addr).await,
            Self::Priority(policy) => policy.note_health_pending(addr).await,
            Self::OutlierDetection(policy) => policy.note_health_pending(addr).await,
            Self::Custom(policy) => policy.note_health_pending(addr).await,
        }
    }

    /// Clear a Watch record without reporting.
    pub async fn note_health_gone(&self, addr: &crate::resolver::ResolvedAddress) {
        match self {
            Self::PickFirst(policy) => policy.note_health_gone(addr).await,
            Self::RoundRobin(policy) => policy.note_health_gone(addr).await,
            Self::WeightedRoundRobin(policy) => policy.note_health_gone(addr).await,
            Self::RingHash(policy) => policy.note_health_gone(addr).await,
            Self::LeastRequest(policy) => policy.note_health_gone(addr).await,
            Self::RandomSubsetting(policy) => policy.note_health_gone(addr).await,
            Self::Priority(policy) => policy.note_health_gone(addr).await,
            Self::OutlierDetection(policy) => policy.note_health_gone(addr).await,
            Self::Custom(policy) => policy.note_health_gone(addr).await,
        }
    }

    /// Record a Watch report for an address.
    pub async fn note_health(&self, addr: &crate::resolver::ResolvedAddress, signal: HealthSignal) {
        match self {
            Self::PickFirst(policy) => policy.note_health(addr, signal).await,
            Self::RoundRobin(policy) => policy.note_health(addr, signal).await,
            Self::WeightedRoundRobin(policy) => policy.note_health(addr, signal).await,
            Self::RingHash(policy) => policy.note_health(addr, signal).await,
            Self::LeastRequest(policy) => policy.note_health(addr, signal).await,
            Self::RandomSubsetting(policy) => policy.note_health(addr, signal).await,
            Self::Priority(policy) => policy.note_health(addr, signal).await,
            Self::OutlierDetection(policy) => policy.note_health(addr, signal).await,
            Self::Custom(policy) => policy.note_health(addr, signal).await,
        }
    }

    /// Last reported health: `None` while no Watch has reported.
    pub async fn health_of(&self, addr: &crate::resolver::ResolvedAddress) -> Option<HealthSignal> {
        match self {
            Self::PickFirst(policy) => policy.health_of(addr).await,
            Self::RoundRobin(policy) => policy.health_of(addr).await,
            Self::WeightedRoundRobin(policy) => policy.health_of(addr).await,
            Self::RingHash(policy) => policy.health_of(addr).await,
            Self::LeastRequest(policy) => policy.health_of(addr).await,
            Self::RandomSubsetting(policy) => policy.health_of(addr).await,
            Self::Priority(policy) => policy.health_of(addr).await,
            Self::OutlierDetection(policy) => policy.health_of(addr).await,
            Self::Custom(policy) => policy.health_of(addr).await,
        }
    }

    /// Fold one ORCA report into an address's weight. Only
    /// `weighted_round_robin` consumes reports; other policies ignore
    /// them. `oob` marks OOB pump reports (per-call reports pause
    /// while OOB is enabled).
    pub async fn note_orca_report(
        &self,
        addr: &crate::resolver::ResolvedAddress,
        report: &crate::orca::OrcaLoadReport,
        oob: bool,
    ) {
        match self {
            Self::WeightedRoundRobin(policy) => policy.note_orca_report(addr, report, oob).await,
            Self::RandomSubsetting(policy) => policy.note_orca_report(addr, report, oob).await,
            Self::Priority(policy) => policy.note_orca_report(addr, report, oob).await,
            Self::OutlierDetection(policy) => policy.note_orca_report(addr, report, oob).await,
            Self::PickFirst(_)
            | Self::RoundRobin(_)
            | Self::RingHash(_)
            | Self::LeastRequest(_)
            | Self::Custom(_) => {}
        }
    }

    /// Pick an address. Ring children need [`Self::pick_hash`].
    pub async fn pick(&self) -> Pick {
        self.pick_hash(None).await
    }

    /// Pick with a request hash for ring policies and their wrappers.
    pub async fn pick_hash(&self, hash: Option<u64>) -> Pick {
        self.pick_tracked(hash, None).await
    }

    pub(crate) async fn pick_tracked(
        &self,
        hash: Option<u64>,
        selection: Option<&mut Selection<'_>>,
    ) -> Pick {
        match self {
            Self::RandomSubsetting(policy) => policy.pick_tracked(hash, selection).await,
            Self::Priority(policy) => policy.pick_tracked(hash, selection).await,
            Self::OutlierDetection(policy) => policy.pick_tracked(hash, selection).await,
            _ => self.pick_child(hash, selection).await,
        }
    }

    /// Wrapper children recurse at the type level. Box only those arms
    /// so ordinary selection and leaf delegation stay allocation-free.
    async fn pick_child(&self, hash: Option<u64>, selection: Option<&mut Selection<'_>>) -> Pick {
        match self {
            Self::RandomSubsetting(_) | Self::Priority(_) | Self::OutlierDetection(_) => {
                Box::pin(self.pick_tracked(hash, selection)).await
            }
            Self::RingHash(policy) => policy.pick_tracked(hash, selection).await,
            Self::PickFirst(policy) => policy.pick().await,
            Self::RoundRobin(policy) => policy.pick().await,
            Self::WeightedRoundRobin(policy) => policy.pick_tracked(selection).await,
            Self::LeastRequest(policy) => policy.pick_tracked(selection).await,
            Self::Custom(policy) => policy.pick_tracked(selection).await,
        }
    }

    /// Prepare `selection` for a call to an address that this policy did not
    /// pick. False if the call must not go there.
    #[cfg(feature = "xds")]
    async fn claim(
        &self,
        addr: &crate::resolver::ResolvedAddress,
        selection: &mut Selection<'_>,
    ) -> bool {
        match self {
            Self::OutlierDetection(policy) => return policy.claim(addr, selection).await,
            Self::RandomSubsetting(policy) => return policy.claim(addr, selection).await,
            Self::WeightedRoundRobin(policy) => policy.claim(addr, selection).await,
            Self::LeastRequest(policy) => policy.claim(addr, selection).await,
            Self::PickFirst(_)
            | Self::RoundRobin(_)
            | Self::RingHash(_)
            | Self::Priority(_)
            | Self::Custom(_) => {}
        }
        true
    }

    /// Record that a call found no connection where the policy last knew one.
    /// Returns whether the policy may now pick another address.
    pub(crate) async fn note_closed(&self, addr: &crate::resolver::ResolvedAddress) -> bool {
        match self {
            Self::RingHash(policy) => policy.note_closed(addr).await,
            Self::RandomSubsetting(policy) => policy.note_closed(addr).await,
            Self::Priority(policy) => policy.note_closed(addr).await,
            Self::OutlierDetection(policy) => policy.note_closed(addr).await,
            Self::PickFirst(_)
            | Self::RoundRobin(_)
            | Self::WeightedRoundRobin(_)
            | Self::LeastRequest(_)
            | Self::Custom(_) => false,
        }
    }

    /// Readiness through a child policy, boxing only wrapper
    /// children. Same result as [`Self::readiness`]; see
    /// [`Self::pick_child`] for why the box is unreachable.
    pub(crate) async fn readiness_direct(&self) -> Readiness {
        match self {
            Self::PickFirst(policy) => policy.readiness().await,
            Self::RoundRobin(policy) => policy.readiness().await,
            Self::WeightedRoundRobin(policy) => policy.readiness().await,
            Self::RingHash(policy) => policy.readiness().await,
            Self::LeastRequest(policy) => policy.readiness().await,
            Self::RandomSubsetting(policy) => Box::pin(policy.readiness()).await,
            Self::Priority(policy) => Box::pin(policy.readiness()).await,
            Self::OutlierDetection(policy) => Box::pin(policy.readiness()).await,
            Self::Custom(policy) => policy.readiness().await,
        }
    }

    /// Record a successful dial on an address.
    pub async fn note_success(&self, addr: &crate::resolver::ResolvedAddress) {
        match self {
            Self::PickFirst(policy) => policy.note_success(addr).await,
            Self::RoundRobin(policy) => policy.note_success(addr).await,
            Self::WeightedRoundRobin(policy) => policy.note_success(addr).await,
            Self::RingHash(policy) => policy.note_success(addr).await,
            Self::LeastRequest(policy) => policy.note_success(addr).await,
            Self::RandomSubsetting(policy) => policy.note_success(addr).await,
            Self::Priority(policy) => policy.note_success(addr).await,
            Self::OutlierDetection(policy) => policy.note_success(addr).await,
            Self::Custom(policy) => policy.note_success(addr).await,
        }
    }

    /// Record a failed dial on an address. `pick_first` tracks one
    /// sticky target, so it ignores which address failed.
    pub async fn note_failure(
        &self,
        addr: &crate::resolver::ResolvedAddress,
        status: crate::status::Status,
    ) {
        match self {
            Self::PickFirst(policy) => policy.note_failure(status).await,
            Self::RoundRobin(policy) => policy.note_failure(addr, status).await,
            Self::WeightedRoundRobin(policy) => policy.note_failure(addr, status).await,
            Self::RingHash(policy) => policy.note_failure(addr, status).await,
            Self::LeastRequest(policy) => policy.note_failure(addr, status).await,
            Self::RandomSubsetting(policy) => policy.note_failure(addr, status).await,
            Self::Priority(policy) => policy.note_failure(addr, status).await,
            Self::OutlierDetection(policy) => policy.note_failure(addr, status).await,
            Self::Custom(policy) => policy.note_failure(addr, status).await,
        }
    }

    /// OOB reporting interval when the policy (or subset/priority/
    /// outlier child) enables OOB; `None` means per-call reports.
    pub async fn wants_oob(&self) -> Option<std::time::Duration> {
        match self {
            Self::WeightedRoundRobin(policy) => policy.wants_oob().await,
            Self::RandomSubsetting(policy) => policy.wants_oob().await,
            Self::Priority(policy) => policy.wants_oob().await,
            Self::OutlierDetection(policy) => policy.wants_oob().await,
            _ => None,
        }
    }

    /// Claim the OOB pump slot for an address.
    pub async fn note_oob_started(&self, addr: &crate::resolver::ResolvedAddress) -> bool {
        match self {
            Self::WeightedRoundRobin(policy) => policy.note_oob_started(addr).await,
            Self::RandomSubsetting(policy) => policy.note_oob_started(addr).await,
            Self::Priority(policy) => policy.note_oob_started(addr).await,
            Self::OutlierDetection(policy) => policy.note_oob_started(addr).await,
            _ => false,
        }
    }

    /// Release the OOB pump slot for an address.
    pub async fn note_oob_gone(&self, addr: &crate::resolver::ResolvedAddress) {
        match self {
            Self::WeightedRoundRobin(policy) => policy.note_oob_gone(addr).await,
            Self::RandomSubsetting(policy) => policy.note_oob_gone(addr).await,
            Self::Priority(policy) => policy.note_oob_gone(addr).await,
            Self::OutlierDetection(policy) => policy.note_oob_gone(addr).await,
            _ => {}
        }
    }

    /// Returns `true` when this policy or a wrapped child might inspect
    /// request metadata for hashing. Avoids cloning header maps for policies
    /// (`pick_first`, `round_robin`, `weighted_round_robin`, `least_request`)
    /// that never hash headers.
    #[inline]
    pub const fn uses_request_hash(&self) -> bool {
        matches!(
            self,
            Self::RingHash(_)
                | Self::RandomSubsetting(_)
                | Self::Priority(_)
                | Self::OutlierDetection(_)
        )
    }

    /// Request hash for ring picks (through subset, priority, and
    /// outlier children). `None` when no hashing policy applies.
    pub fn request_hash(&self, md: &crate::Metadata) -> Option<u64> {
        match self {
            Self::RingHash(policy) => policy.request_hash(md),
            Self::RandomSubsetting(policy) => policy.request_hash(md),
            Self::Priority(policy) => policy.request_hash(md),
            Self::OutlierDetection(policy) => policy.request_hash(md),
            _ => None,
        }
    }

    /// Start tracking one attempt for least-request counts
    /// (through subset, priority, and outlier children). Other
    /// policies yield an empty guard that counts nothing.
    pub async fn track_start(&self, addr: &crate::resolver::ResolvedAddress) -> LrTrack {
        match self {
            Self::LeastRequest(policy) => policy.track_start(addr).await,
            Self::RandomSubsetting(policy) => policy.track_start(addr).await,
            Self::Priority(policy) => policy.track_start(addr).await,
            Self::OutlierDetection(policy) => policy.track_start(addr).await,
            _ => LrTrack::empty(),
        }
    }

    /// Record one completed call's outcome for outlier detection
    /// (A50). Only `outlier_detection` consumes outcomes; wrappers
    /// route to the owning child; other policies ignore them. Never
    /// blocks: contended locks drop the sample.
    pub fn note_call_status(
        &self,
        addr: &crate::resolver::ResolvedAddress,
        status: &crate::status::Status,
    ) {
        match self {
            Self::OutlierDetection(policy) => policy.note_call_status(addr, status),
            Self::RandomSubsetting(policy) => policy.note_call_status(addr, status),
            Self::Priority(policy) => policy.note_call_status(addr, status),
            Self::PickFirst(_)
            | Self::RoundRobin(_)
            | Self::WeightedRoundRobin(_)
            | Self::RingHash(_)
            | Self::LeastRequest(_)
            | Self::Custom(_) => {}
        }
    }

    /// Child connectivity snapshot for priority failover (A56).
    /// Pure observation: no timers start, stop, or expire here.
    pub(crate) async fn readiness(&self) -> Readiness {
        match self {
            Self::PickFirst(policy) => policy.readiness().await,
            Self::RoundRobin(policy) => policy.readiness().await,
            Self::WeightedRoundRobin(policy) => policy.readiness().await,
            Self::RingHash(policy) => policy.readiness().await,
            Self::LeastRequest(policy) => policy.readiness().await,
            Self::RandomSubsetting(policy) => policy.readiness().await,
            Self::Priority(policy) => policy.readiness().await,
            Self::OutlierDetection(policy) => policy.readiness().await,
            Self::Custom(policy) => policy.readiness().await,
        }
    }
}

fn registry() -> &'static Mutex<HashMap<String, Arc<dyn LbPolicyFactory>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<dyn LbPolicyFactory>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register an LB policy factory. Call during initialization, before
/// channels select; re-registering a name replaces its factory.
pub fn register_lb_policy_factory(factory: Arc<dyn LbPolicyFactory>) {
    if let Ok(mut guard) = registry().lock() {
        guard.insert(factory.name().to_owned(), factory);
    }
}

/// Build a policy from outside this crate. `None` when no such policy is
/// registered.
pub(crate) fn build_custom(
    name: &str,
    options: &str,
) -> Option<Result<Arc<dyn LoadBalancer>, crate::Status>> {
    // The factory runs without the lock, so it may use the registry itself.
    let factory = registry().lock().ok()?.get(name).cloned()?;
    factory.build(options)
}

/// Whether a factory is registered for `name`.
#[must_use]
pub fn is_policy_registered(name: &str) -> bool {
    registry()
        .lock()
        .is_ok_and(|guard| guard.contains_key(name))
}

/// Register every policy factory this build ships. Channels call
/// this at build; direct constructors of wrapper policies
/// (`priority`, `outlier_detection`, `random_subsetting_experimental`)
/// need it too, since child selection resolves through the registry.
/// Idempotent.
pub fn ensure_default_policies_registered() {
    ensure_least_request_registered();
    ensure_outlier_detection_registered();
    ensure_pick_first_registered();
    ensure_priority_registered();
    ensure_random_subsetting_registered();
    ensure_ring_hash_registered();
    ensure_round_robin_registered();
    ensure_weighted_round_robin_registered();
}

/// Select the first `loadBalancingConfig` entry with a registered
/// factory (A24). Returns `None` when the document lists no LB config
/// or none of its policies is registered.
#[must_use]
pub fn select_lb_policy(config: &ServiceConfig) -> Option<SelectedPolicy> {
    let entry = first_registered_policy(config.lb_policies())?;
    Some(SelectedPolicy {
        name: entry.name().to_owned(),
        policy: entry.clone(),
    })
}

pub(crate) fn first_registered_policy(policies: &[LbPolicyConfig]) -> Option<&LbPolicyConfig> {
    let guard = registry().lock().ok()?;
    policies
        .iter()
        .find(|entry| guard.contains_key(entry.name()))
}

#[cfg(test)]
mod tests {
    use super::{is_policy_registered, register_lb_policy_factory, select_lb_policy};
    use crate::service_config::ServiceConfig;
    use std::sync::Arc;

    struct Probe(&'static str);

    impl super::LbPolicyFactory for Probe {
        fn name(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn selects_first_registered_in_preference_order() {
        register_lb_policy_factory(Arc::new(Probe("round_robin")));
        let config = ServiceConfig::parse(
            r#"{"loadBalancingConfig": [{"no_such_policy": {}}, {"round_robin": {}}]}"#,
        )
        .expect("parses");
        let selected = select_lb_policy(&config).expect("selected");
        assert_eq!(selected.name, "round_robin");
        assert!(is_policy_registered("round_robin"));
        assert!(!is_policy_registered("no_such_policy"));
    }

    #[test]
    fn no_selection_without_config_or_factory() {
        let bare = ServiceConfig::parse(r#"{"methodConfig": []}"#).expect("parses");
        assert!(select_lb_policy(&bare).is_none());
        let config =
            ServiceConfig::parse(r#"{"loadBalancingConfig": [{"lb_unit_unregistered": {}}]}"#)
                .expect("parses");
        assert!(select_lb_policy(&config).is_none());
    }
}
