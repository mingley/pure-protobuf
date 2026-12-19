//! weighted_round_robin: static stride scheduling over ORCA-weighted endpoints (A58/A114).
//!
//! A superset of `round_robin`: each resolver address carries readiness
//! (tried on pick, backed off after a failed dial) and an ORCA weight
//! (`UpdateWeight` per load report, `GetWeight` with blackout and
//! expiration). Picks use static stride over the ready set,
//! rebuilt lazily at `weight_update_period` (floored at 100ms), when the
//! ready set changes, or when a first report takes effect. With fewer than
//! two weighted endpoints every member schedules at weight 1 and the
//! policy behaves as `round_robin`; zero-weight members schedule at the
//! average. Health gating matches `round_robin` (A17): unhealthy and
//! health-pending addresses leave the ready set. Reports are advisory:
//! per-call ingestion pauses while OOB is enabled, and OOB failures never
//! mark addresses unhealthy.

use super::{HealthSignal, LbPolicyFactory, Pick, Readiness, register_lb_policy_factory};
use crate::orca::OrcaLoadReport;
use crate::resolver::ResolvedAddress;
use crate::service_config::WeightedRoundRobinConfig;
use crate::status::Status;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

/// Floor for `weight_update_period` (A58: values below 100ms cap at 100ms).
const MIN_WEIGHT_UPDATE_PERIOD: Duration = Duration::from_millis(100);

/// weighted_round_robin policy state shared by a channel's picks.
#[derive(Debug)]
pub struct WeightedRoundRobin {
    config: WeightedRoundRobinConfig,
    state: Mutex<State>,
    changed: watch::Receiver<u64>,
    bump: watch::Sender<u64>,
}

#[derive(Debug)]
struct State {
    /// Resolver order; readiness and weights consulted per pick.
    addresses: Vec<ResolvedAddress>,
    /// Per-address failure state; absent means ready.
    down: HashMap<ResolvedAddress, Down>,
    /// A17 health reports; absent means unknown (treated ready
    /// unless the address is still awaiting its first Watch).
    unhealthy: HashSet<ResolvedAddress>,
    /// Addresses with a Watch in flight but no report yet.
    health_pending: HashSet<ResolvedAddress>,
    /// One identity and weight per current resolver address.
    weights: HashMap<ResolvedAddress, EndpointWeight>,
    /// Live scheduler, rebuilt when stale (see `pick`).
    scheduler: Option<Scheduler>,
    /// Accepted/ignored report and rebuild counters (A78 hooks).
    stats: WrrStats,
    last_error: Option<Status>,
}

#[derive(Clone, Debug)]
struct Down {
    until: Instant,
    rounds: u32,
}

/// Resolver membership, independent of connection and scheduler lifetimes.
#[derive(Debug)]
struct Member {
    address: ResolvedAddress,
    pumping: AtomicBool,
    // An installed transport starts at generation one. A new resolver
    // membership starts a new sequence even at the same address.
    disabled_through: AtomicU64,
    retired: Option<watch::Receiver<()>>,
}

/// A selected WRR endpoint. Both handles are shared across calls.
pub(super) struct ReportTarget {
    policy: Arc<WeightedRoundRobin>,
    member: Arc<Member>,
}

impl ReportTarget {
    pub(super) fn period(&self) -> Option<Duration> {
        let config = &self.policy.config;
        config
            .enable_oob_load_report
            .then_some(config.oob_reporting_period)
    }

    pub(super) fn claim(self) -> Option<OobLease> {
        if self.member.pumping.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(OobLease {
            policy: Arc::downgrade(&self.policy),
            member: self.member,
        })
    }

    pub(super) async fn record(&self, report: &OrcaLoadReport) -> bool {
        self.policy
            .record(&self.member.address, report, false, Some(&self.member))
            .await
    }
}

/// A pump releases only the membership it claimed. Holding a weak policy
/// lets a deactivated child stop its pumps even on a shared transport.
pub(crate) struct OobLease {
    policy: Weak<WeightedRoundRobin>,
    member: Arc<Member>,
}

impl OobLease {
    pub(crate) fn disabled(&self, generation: u64) -> bool {
        self.member.disabled_through.load(Ordering::Relaxed) >= generation
    }

    pub(crate) fn disable(&self, generation: u64) {
        // Dropping this lease publishes the marker to the next owner.
        self.member
            .disabled_through
            .fetch_max(generation, Ordering::Relaxed);
    }

    pub(crate) async fn retired(&self) {
        if let Some(mut retired) = self.member.retired.clone() {
            retired.changed().await.ok();
        }
    }

    pub(crate) async fn publish(&self, report: &OrcaLoadReport) -> bool {
        let Some(policy) = self.policy.upgrade() else {
            return false;
        };
        policy
            .record(&self.member.address, report, true, Some(&self.member))
            .await
    }
}

impl Drop for OobLease {
    fn drop(&mut self) {
        self.member.pumping.store(false, Ordering::Release);
    }
}

/// A58 weight lifecycle for one endpoint: `weight` from the last accepted
/// report, `last_updated` gating expiration, `non_empty_since` gating
/// blackout (reset on re-READY and on expiry).
#[derive(Debug)]
struct EndpointWeight {
    member: Arc<Member>,
    // Its drop also wakes a pump blocked on a silent peer or in backoff.
    _lifetime: Option<watch::Sender<()>>,
    weight: f64,
    last_updated: Option<Instant>,
    non_empty_since: Option<Instant>,
}

impl EndpointWeight {
    fn new(addr: &ResolvedAddress, oob: bool) -> Self {
        let (lifetime, retired) = oob.then(|| watch::channel(())).unzip();
        Self {
            member: Arc::new(Member {
                address: addr.clone(),
                pumping: AtomicBool::new(false),
                disabled_through: AtomicU64::new(0),
                retired,
            }),
            _lifetime: lifetime,
            weight: 0.0,
            last_updated: None,
            non_empty_since: None,
        }
    }

    /// A58 `UpdateWeight`: fold one report into the weight. Returns
    /// whether the weight changed for reporting.
    fn update(
        &mut self,
        report: &OrcaLoadReport,
        metric_names: &[String],
        error_penalty: f64,
        now: Instant,
    ) -> bool {
        let Some(utilization) = crate::orca::utilization(report, metric_names) else {
            return false;
        };
        let qps = crate::orca::qps(report);
        if qps <= 0.0 {
            return false;
        }
        let utilization = utilization + crate::orca::eps(report) / qps * error_penalty;
        if utilization <= 0.0 || !utilization.is_finite() {
            return false;
        }
        let weight = qps / utilization;
        if weight <= 0.0 || !weight.is_finite() {
            return false;
        }
        if self.non_empty_since.is_none() {
            self.non_empty_since = Some(now);
        }
        self.last_updated = Some(now);
        let moved = (self.weight - weight).abs() > f64::EPSILON || self.weight == 0.0;
        self.weight = weight;
        moved
    }

    /// A58 `GetWeight`: the effective weight now, or 0 while blacked out
    /// or expired (expiry also re-arms the blackout).
    fn get(&mut self, now: Instant, blackout: Duration, expiration: Duration) -> f64 {
        let Some(updated) = self.last_updated else {
            return 0.0;
        };
        if now.duration_since(updated) >= expiration {
            self.non_empty_since = None;
            return 0.0;
        }
        if !blackout.is_zero()
            && self
                .non_empty_since
                .is_none_or(|since| now.duration_since(since) < blackout)
        {
            return 0.0;
        }
        self.weight
    }
}

/// Live scheduler over one ready-set snapshot.
#[derive(Debug)]
struct Scheduler {
    members: Vec<ResolvedAddress>,
    schedule: StaticStride,
    built_at: Instant,
    retry_at: Option<Instant>,
}

impl Scheduler {
    fn pick(&mut self) -> Pick {
        self.members
            .get(self.schedule.pick())
            .cloned()
            .map_or(Pick::Wait, Pick::Use)
    }
}

/// Static stride for A58, following gRPC-Go and C++. A pass gives a member
/// its weight divided by the largest weight. An endpoint gets one pick
/// when its accumulated share crosses a whole unit. The largest endpoint
/// always runs, so a pick never inspects more than one full pass.
#[derive(Debug)]
struct StaticStride {
    next: usize,
    count: usize,
    strides: Vec<Stride>,
}

#[derive(Debug)]
struct Stride {
    step: u64,
    phase: u64,
}

impl Stride {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite positive weights are scaled to a fraction of one u64 turn"
    )]
    fn new(weight: f64, maximum: f64, phase: u64) -> Self {
        let share = weight / maximum;
        // Reserve at least one tick for positive shares below one tick.
        // A full share saturates at MAX and is picked on every visit.
        let step = (share * u64::MAX as f64).round() as u64;
        Self {
            step: step.max(1),
            phase,
        }
    }

    fn due(&mut self) -> bool {
        let (phase, carry) = self.phase.overflowing_add(self.step);
        self.phase = phase;
        carry || self.step == u64::MAX
    }
}

impl StaticStride {
    fn new(weights: &[f64]) -> Self {
        let count = weights.len();
        let mut rng = super::SplitMix64::seed();
        let next = usize::try_from(rng.next() % count.max(1) as u64).unwrap_or_default();
        // Equal shares, including the unweighted fallback, need only a cursor.
        let strides = if weights.windows(2).all(|w| w.first() == w.last()) {
            Vec::new()
        } else {
            let maximum = weights.iter().copied().fold(0.0, f64::max);
            weights
                .iter()
                .map(|w| Stride::new(*w, maximum, rng.next()))
                .collect()
        };
        Self {
            next,
            count,
            strides,
        }
    }

    fn pick(&mut self) -> usize {
        loop {
            let index = self.next;
            self.next += 1;
            if self.next >= self.count {
                self.next = 0;
            }
            if self.strides.get_mut(index).is_none_or(Stride::due) {
                return index;
            }
        }
    }
}

/// Advisory-report counters polled by observability (A78 hooks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WrrStats {
    /// Reports that moved an endpoint weight.
    pub reports_accepted: u64,
    /// Reports ignored (no usable utilization/QPS, unknown address, or
    /// per-call reports while OOB is enabled).
    pub reports_ignored: u64,
    /// Scheduler rebuilds after refresh, readiness changes or first usable reports.
    pub scheduler_rebuilds: u64,
}

impl WeightedRoundRobin {
    /// Build from a service-config document: the `weighted_round_robin`
    /// entry's config when selected, else defaults (per-call reports).
    /// Config snapshots at channel build, like `pick_first`.
    #[must_use]
    pub fn from_config(config: Option<&crate::service_config::ServiceConfig>) -> Arc<Self> {
        let config = config
            .and_then(|doc| {
                doc.lb_policies().iter().find_map(|entry| match entry {
                    crate::service_config::LbPolicyConfig::WeightedRoundRobin(config) => {
                        Some(config.clone())
                    }
                    _ => None,
                })
            })
            .unwrap_or_default();
        Self::with_config(config)
    }

    /// Build with an explicit config (tests and direct construction).
    #[must_use]
    pub fn with_config(config: WeightedRoundRobinConfig) -> Arc<Self> {
        let (bump, changed) = watch::channel(0);
        Arc::new(Self {
            config,
            state: Mutex::new(State {
                addresses: Vec::new(),
                down: HashMap::new(),
                unhealthy: HashSet::new(),
                health_pending: HashSet::new(),
                weights: HashMap::new(),
                scheduler: None,
                stats: WrrStats::default(),
                last_error: None,
            }),
            changed,
            bump,
        })
    }

    /// Effective config (snapshot at build).
    #[must_use]
    pub fn config(&self) -> &WeightedRoundRobinConfig {
        &self.config
    }

    /// OOB reporting interval when enabled; the pool pumps one OOB stream
    /// per subchannel at this period. `None` means per-call reports.
    #[must_use]
    pub async fn wants_oob(&self) -> Option<Duration> {
        let _state = self.state.lock().await;
        self.config
            .enable_oob_load_report
            .then_some(self.config.oob_reporting_period)
    }

    /// Reconcile a new address list. Surviving addresses keep readiness
    /// and weights (no flap on reorder); removed ones are forgotten.
    /// The scheduler rebuilds lazily on the next pick.
    pub async fn update(&self, addresses: Vec<ResolvedAddress>) {
        let mut state = self.state.lock().await;
        if addresses == state.addresses {
            return;
        }
        let mut weights = HashMap::with_capacity(addresses.len());
        for addr in &addresses {
            weights.entry(addr.clone()).or_insert_with(|| {
                state.weights.remove(addr).unwrap_or_else(|| {
                    EndpointWeight::new(addr, self.config.enable_oob_load_report)
                })
            });
        }
        state.down.retain(|addr, _| weights.contains_key(addr));
        state.unhealthy.retain(|addr| weights.contains_key(addr));
        state
            .health_pending
            .retain(|addr| weights.contains_key(addr));
        state.weights = weights;
        // An address can disappear and rejoin between picks. Its old
        // schedule must expire even when the next snapshot looks identical.
        state.scheduler = None;
        state.addresses = addresses;
        self.bump
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// Pick by static stride over the ready set, or wait/fail when none is usable.
    /// Expired backoffs rejoin lazily and re-arm their weight blackout
    /// (A58 `OnSubchannelBecomesReady`).
    pub async fn pick(&self) -> Pick {
        let mut state = self.state.lock().await;
        self.pick_locked(&mut state)
    }

    pub(super) async fn pick_tracked(
        self: &Arc<Self>,
        selection: Option<&mut super::Selection>,
    ) -> Pick {
        let mut state = self.state.lock().await;
        let pick = self.pick_locked(&mut state);
        if let (Some(selection), Pick::Use(addr)) = (selection, &pick) {
            selection.reports.weighted = state.weights.get(addr).map(|weight| ReportTarget {
                policy: Arc::clone(self),
                member: Arc::clone(&weight.member),
            });
        }
        pick
    }

    fn pick_locked(&self, state: &mut State) -> Pick {
        if state.addresses.is_empty() {
            return Pick::Fail(Status::unavailable("weighted_round_robin: no addresses"));
        }
        let now = Instant::now();
        let update_period = self
            .config
            .weight_update_period
            .max(MIN_WEIGHT_UPDATE_PERIOD);
        if let Some(scheduler) = &mut state.scheduler {
            if scheduler.retry_at.is_none_or(|at| now < at)
                && now.duration_since(scheduler.built_at) < update_period
            {
                return scheduler.pick();
            }
        }
        // Ready membership changes invalidate the scheduler immediately.
        // A timed backoff is the only transition that needs no notification.
        let mut retry_at: Option<Instant> = None;
        let State { down, weights, .. } = state;
        down.retain(|addr, failure| {
            if failure.until > now {
                retry_at = Some(retry_at.map_or(failure.until, |at| at.min(failure.until)));
                return true;
            }
            if let Some(weight) = weights.get_mut(addr) {
                weight.non_empty_since = None;
            }
            false
        });
        let ready: Vec<_> = state
            .addresses
            .iter()
            .filter(|addr| {
                !state.down.contains_key(*addr)
                    && !state.unhealthy.contains(*addr)
                    && !state.health_pending.contains(*addr)
            })
            .cloned()
            .collect();
        if ready.is_empty() {
            state.scheduler = None;
            if state
                .health_pending
                .iter()
                .any(|addr| !state.down.contains_key(addr) && !state.unhealthy.contains(addr))
            {
                return Pick::Wait;
            }
            return state.last_error.clone().map_or(Pick::Wait, Pick::Fail);
        }
        let weights = self.effective_weights(state, &ready, now);
        let mut schedule = StaticStride::new(&weights);
        // A refresh with unchanged equal shares continues the same cycle.
        if let Some(old) = state.scheduler.take() {
            if schedule.strides.is_empty()
                && old.schedule.strides.is_empty()
                && old.members == ready
            {
                schedule.next = old.schedule.next;
            }
        }
        let scheduler = state.scheduler.insert(Scheduler {
            members: ready,
            schedule,
            built_at: now,
            retry_at,
        });
        state.stats.scheduler_rebuilds += 1;
        scheduler.pick()
    }

    /// A58 scheduler weights for `ready`: `GetWeight` per member, all 1.0
    /// when fewer than two members carry load info, zero members at the
    /// average otherwise.
    fn effective_weights(
        &self,
        state: &mut State,
        ready: &[ResolvedAddress],
        now: Instant,
    ) -> Vec<f64> {
        let mut raw = Vec::with_capacity(ready.len());
        for addr in ready {
            let weight = state
                .weights
                .get_mut(addr)
                .map(|entry| {
                    entry.get(
                        now,
                        self.config.blackout_period,
                        self.config.weight_expiration_period,
                    )
                })
                .unwrap_or(0.0);
            raw.push(weight);
        }
        let mut known = 0usize;
        let mut average = 0.0;
        for &weight in &raw {
            if weight > 0.0 {
                known += 1;
                // Online mean avoids overflowing the sum of finite reports.
                average += (weight - average) / known as f64;
            }
        }
        if known < 2 {
            raw.fill(1.0);
        } else {
            for weight in &mut raw {
                if *weight == 0.0 {
                    *weight = average;
                }
            }
        }
        raw
    }

    /// Fold one ORCA report (per-call trailer or OOB message) into an
    /// address's weight. Unknown addresses and reports without usable
    /// utilization/QPS are ignored; per-call reports are ignored while
    /// OOB is enabled (pass `oob: true` for OOB pump reports).
    pub async fn note_orca_report(
        &self,
        addr: &ResolvedAddress,
        report: &OrcaLoadReport,
        oob: bool,
    ) {
        self.record(addr, report, oob, None).await;
    }

    async fn record(
        &self,
        addr: &ResolvedAddress,
        report: &OrcaLoadReport,
        oob: bool,
        expected: Option<&Arc<Member>>,
    ) -> bool {
        let mut state = self.state.lock().await;
        let Some(entry) = state.weights.get_mut(addr) else {
            state.stats.reports_ignored += 1;
            return false;
        };
        if (!oob && self.config.enable_oob_load_report)
            || expected.is_some_and(|member| !Arc::ptr_eq(member, &entry.member))
        {
            state.stats.reports_ignored += 1;
            return false;
        }
        let first_report = entry.non_empty_since.is_none();
        let moved = entry.update(
            report,
            &self.config.metric_names_for_computing_utilization,
            self.config.error_utilization_penalty,
            Instant::now(),
        );
        // Eagerly incorporate initial load, then batch subsequent changes
        // at the configured weight update period.
        if first_report && entry.non_empty_since.is_some() && self.config.blackout_period.is_zero()
        {
            state.scheduler = None;
        }
        if moved {
            state.stats.reports_accepted += 1;
        } else {
            state.stats.reports_ignored += 1;
        }
        true
    }

    /// Effective `GetWeight` per address now, for observability (A78
    /// hooks) and tests. Blacked-out and expired entries read 0.
    pub async fn weights_snapshot(&self) -> Vec<(ResolvedAddress, f64)> {
        let mut state = self.state.lock().await;
        let now = Instant::now();
        let blackout = self.config.blackout_period;
        let expiration = self.config.weight_expiration_period;
        let addrs = state.addresses.clone();
        addrs
            .into_iter()
            .map(|addr| {
                let weight = state
                    .weights
                    .get_mut(&addr)
                    .map(|entry| entry.get(now, blackout, expiration))
                    .unwrap_or(0.0);
                (addr, weight)
            })
            .collect()
    }

    /// Advisory-report counters (A78 hooks).
    pub async fn stats(&self) -> WrrStats {
        self.state.lock().await.stats
    }

    /// Record a successful dial: the address is ready and its failure
    /// state clears. Clearing early (before backoff expiry) also re-arms
    /// the weight blackout, as a re-READY does.
    pub async fn note_success(&self, addr: &ResolvedAddress) {
        let mut state = self.state.lock().await;
        // No let-chains: MSRV 1.85 predates them (E0658).
        if state.down.remove(addr).is_some() {
            state.scheduler = None;
            if let Some(weight) = state.weights.get_mut(addr) {
                weight.non_empty_since = None;
            }
        }
    }

    /// Record a Watch starting for a freshly dialed address: it stays
    /// out of the scheduler until the first report (A17 CONNECTING).
    /// Returns whether this call newly marked the address.
    pub async fn note_health_pending(&self, addr: &ResolvedAddress) -> bool {
        let mut state = self.state.lock().await;
        let admitted =
            state.weights.contains_key(addr) && state.health_pending.insert(addr.clone());
        if admitted {
            state.scheduler = None;
        }
        admitted
    }

    /// Retire the watch and its last signal so a new connection can
    /// obtain fresh health even after an unhealthy transport closed.
    pub async fn note_health_gone(&self, addr: &ResolvedAddress) {
        let mut state = self.state.lock().await;
        let pending = state.health_pending.remove(addr);
        if state.unhealthy.remove(addr) || pending {
            state.scheduler = None;
            self.bump
                .send_modify(|generation| *generation = generation.wrapping_add(1));
        }
    }

    /// Record a Watch report: unhealthy addresses leave the scheduler
    /// immediately; healthy ones (re)join. Unknown addresses are ignored.
    pub async fn note_health(&self, addr: &ResolvedAddress, signal: HealthSignal) {
        let mut state = self.state.lock().await;
        if !state.addresses.contains(addr) {
            return;
        }
        let pending = state.health_pending.remove(addr);
        let changed = match signal {
            HealthSignal::Healthy => state.unhealthy.remove(addr),
            HealthSignal::Unhealthy => state.unhealthy.insert(addr.clone()),
        };
        if pending || changed {
            state.scheduler = None;
        }
        self.bump
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// Last reported health: `None` while no Watch has reported.
    /// Unknown addresses report `None`.
    pub async fn health_of(&self, addr: &ResolvedAddress) -> Option<HealthSignal> {
        let state = self.state.lock().await;
        if !state.addresses.contains(addr) || state.health_pending.contains(addr) {
            return None;
        }
        Some(if state.unhealthy.contains(addr) {
            HealthSignal::Unhealthy
        } else {
            HealthSignal::Healthy
        })
    }

    /// Record a failed dial: the address backs off exponentially
    /// (same 1s × 1.6, 120s cap as pick_first) and rejoins when the
    /// backoff lapses. Wakes waiters.
    pub async fn note_failure(&self, addr: &ResolvedAddress, status: Status) {
        let mut state = self.state.lock().await;
        let rounds = state.down.get(addr).map_or(0, |down| down.rounds);
        let delay = super::pick_first::transient_backoff(rounds);
        state.down.insert(
            addr.clone(),
            Down {
                until: Instant::now() + delay,
                rounds: rounds.saturating_add(1),
            },
        );
        state.scheduler = None;
        state.last_error = Some(status);
        self.bump
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// Claim the OOB pump slot for an address: true when this call newly
    /// claimed it (the caller spawns the pump), false when one runs.
    pub async fn note_oob_started(&self, addr: &ResolvedAddress) -> bool {
        let state = self.state.lock().await;
        state
            .weights
            .get(addr)
            .is_some_and(|weight| !weight.member.pumping.swap(true, Ordering::AcqRel))
    }

    /// Release the OOB pump slot (drain, discard, shutdown, or
    /// UNIMPLEMENTED from a backend without the OOB service).
    pub async fn note_oob_gone(&self, addr: &ResolvedAddress) {
        if let Some(entry) = self.state.lock().await.weights.get(addr) {
            entry.member.pumping.store(false, Ordering::Release);
        }
    }

    /// Movement notifications: list updates and failures. Backoff
    /// expiry and weight moves bump nothing; waiters re-poll as well
    /// as watch.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.clone()
    }

    /// Child connectivity snapshot for priority failover (A56).
    /// Ready when some address is pickable; Connecting when a Watch
    /// is still in flight (a dial is trying); else
    /// TransientFailure. Pure observation: expired backoffs read as
    /// usable but are not pruned here; picks do that. ORCA weights
    /// never affect usability.
    pub(crate) async fn readiness(&self) -> Readiness {
        let state = self.state.lock().await;
        let now = tokio::time::Instant::now();
        let usable = |addr: &ResolvedAddress| {
            state.down.get(addr).is_none_or(|down| down.until <= now)
                && !state.unhealthy.contains(addr)
                && !state.health_pending.contains(addr)
        };
        if state.addresses.iter().any(usable) {
            return Readiness::Ready;
        }
        if state
            .addresses
            .iter()
            .any(|addr| state.health_pending.contains(addr))
        {
            return Readiness::Connecting;
        }
        Readiness::TransientFailure
    }
}

/// Factory registering `weighted_round_robin` for A24 selection.
#[derive(Debug, Default)]
pub struct WeightedRoundRobinFactory;

impl LbPolicyFactory for WeightedRoundRobinFactory {
    fn name(&self) -> &str {
        "weighted_round_robin"
    }
}

/// Register `weighted_round_robin`, once. Called on the
/// resolver-channel path so selected configs need no user setup.
pub(crate) fn ensure_registered() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        register_lb_policy_factory(Arc::new(WeightedRoundRobinFactory));
    });
}

#[cfg(test)]
mod tests {
    use super::{Pick, StaticStride, WeightedRoundRobin};
    use crate::orca::OrcaLoadReport;
    use crate::resolver::ResolvedAddress;
    use crate::service_config::WeightedRoundRobinConfig;
    use std::time::Duration;

    fn tcp(n: u8) -> ResolvedAddress {
        ResolvedAddress::Tcp(format!("10.0.0.{n}:80").parse().expect("addr"))
    }

    fn down() -> crate::status::Status {
        crate::status::Status::unavailable("down")
    }

    fn report(utilization: f64, qps: f64) -> OrcaLoadReport {
        let mut r = OrcaLoadReport::new();
        r.set_application_utilization(utilization);
        r.set_rps_fractional(qps);
        r
    }

    fn fast_config() -> WeightedRoundRobinConfig {
        WeightedRoundRobinConfig {
            blackout_period: Duration::ZERO,
            weight_update_period: Duration::from_millis(100),
            ..WeightedRoundRobinConfig::default()
        }
    }

    #[test]
    fn equal_shares_visit_every_endpoint_once_per_pass() {
        for n in [1, 2, 3, 17, 129] {
            let mut schedule = StaticStride::new(&vec![3.25; n]);
            assert!(schedule.strides.is_empty());
            for _ in 0..16 {
                let mut picked = (0..n).map(|_| schedule.pick()).collect::<Vec<_>>();
                picked.sort_unstable();
                assert!(picked.into_iter().eq(0..n));
            }
        }
    }

    #[test]
    fn variable_shares_track_weights_and_extreme_values_make_progress() {
        let weights = [1.0, 3.0, 8.0, 20.0, 32.0];
        let mut actual = [0u64; 5];
        let mut schedule = StaticStride::new(&weights);
        for _ in 0..64_000 {
            actual[schedule.pick()] += 1;
        }
        for (count, weight) in actual.into_iter().zip(weights) {
            assert!(
                (count as f64 - 1_000.0 * weight).abs() <= 2.0,
                "{weight} selected {count} times"
            );
        }
        for w in [f64::MAX, f64::MIN_POSITIVE, f64::from_bits(2)] {
            let mut schedule = StaticStride::new(&[w, w / 2.0]);
            let top = (0..90).filter(|_| schedule.pick() == 0).count();
            assert!((59..=61).contains(&top), "{top}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_weight_uses_mean_even_for_large_reports() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2), tcp(3)]).await;
        for n in [1, 2] {
            wrr.note_orca_report(&tcp(n), &report(1.0, f64::MAX), false)
                .await;
        }
        let mut seen = [0usize; 3];
        for _ in 0..30 {
            match wrr.pick().await {
                Pick::Use(addr) if addr == tcp(1) => seen[0] += 1,
                Pick::Use(addr) if addr == tcp(2) => seen[1] += 1,
                Pick::Use(addr) if addr == tcp(3) => seen[2] += 1,
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert_eq!(seen, [10; 3]);
    }

    #[test]
    fn each_stride_tracks_its_share_across_starting_phases() {
        // Over n visits a stride serves either floor(n * share) or its
        // ceiling. The extreme phases also exercise fixed-point overflow.
        for phase in [0, 1, 0x5f37_7a15_8b9d_2a3e, u64::MAX] {
            for numerator in [1u64, 2, 7, 13, 63, 64] {
                let mut step = super::Stride::new(numerator as f64, 64.0, phase);
                let mut hits = 0u64;
                for visits in 1u64..=512 {
                    hits += u64::from(step.due());
                    assert!((64 * hits).abs_diff(visits * numerator) < 64);
                }
            }
        }
    }

    #[test]
    fn schedule_spreads_proportionally() {
        // 3:1 weights over 400 picks stay within a tight band.
        let mut schedule = StaticStride::new(&[3.0, 1.0]);
        let mut hits = [0u32; 2];
        for _ in 0..400 {
            hits[schedule.pick()] += 1;
        }
        assert!(hits[0] >= 280 && hits[0] <= 320, "hits: {hits:?}");
        assert_eq!(hits[0] + hits[1], 400);
    }

    #[test]
    fn schedule_smooths_bursts() {
        // No member waits more than its period: with 3:1 weights the
        // light member appears at least every 5 picks.
        let mut schedule = StaticStride::new(&[3.0, 1.0]);
        let mut gap = 0;
        for _ in 0..40 {
            if schedule.pick() == 1 {
                gap = 0;
            } else {
                gap += 1;
                assert!(gap <= 5, "long gap without the light member");
            }
        }
    }

    #[tokio::test]
    async fn no_reports_behaves_as_round_robin() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        let mut seen = [0u32; 2];
        for _ in 0..20 {
            match wrr.pick().await {
                Pick::Use(a) if a == tcp(1) => seen[0] += 1,
                Pick::Use(a) if a == tcp(2) => seen[1] += 1,
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert_eq!(seen, [10, 10]);
    }

    #[tokio::test]
    async fn weights_converge_to_reported_ratio() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        // Equal QPS, 3x utilization gap: endpoint 2 weighs 3x endpoint 1.
        wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
            .await;
        wrr.note_orca_report(&tcp(2), &report(0.3, 100.0), false)
            .await;
        let mut hits = [0u32; 2];
        for _ in 0..400 {
            match wrr.pick().await {
                Pick::Use(a) if a == tcp(1) => hits[0] += 1,
                Pick::Use(a) if a == tcp(2) => hits[1] += 1,
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert!(hits[1] >= 280 && hits[1] <= 320, "hits: {hits:?}");
        let stats = wrr.stats().await;
        assert_eq!(stats.reports_accepted, 2);
        assert_eq!(stats.reports_ignored, 0);
        assert!(stats.scheduler_rebuilds >= 1);
    }

    #[tokio::test(start_paused = true)]
    async fn rejoining_between_picks_clears_the_old_schedule() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
            .await;
        wrr.note_orca_report(&tcp(2), &report(0.1, 100.0), false)
            .await;
        let _ = wrr.pick().await;
        wrr.update(vec![tcp(1)]).await;
        wrr.update(vec![tcp(1), tcp(2)]).await;

        // Only the first member retains its report, so A58 falls back to
        // equal weights even before the periodic scheduler refresh.
        let mut rejoined = 0;
        for _ in 0..20 {
            if matches!(wrr.pick().await, Pick::Use(addr) if addr == tcp(2)) {
                rejoined += 1;
            }
        }
        assert_eq!(rejoined, 10);
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
    }

    #[tokio::test]
    async fn single_weighted_endpoint_stays_round_robin() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_orca_report(&tcp(1), &report(0.1, 100.0), false)
            .await;
        let mut seen = [0u32; 2];
        for _ in 0..20 {
            match wrr.pick().await {
                Pick::Use(a) if a == tcp(1) => seen[0] += 1,
                Pick::Use(a) if a == tcp(2) => seen[1] += 1,
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert_eq!(seen, [10, 10]);
    }

    #[tokio::test(start_paused = true)]
    async fn changing_reports_share_the_interval_but_health_remains_immediate() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        for n in [1, 2] {
            wrr.note_orca_report(&tcp(n), &report(0.5, 100.0), false)
                .await;
        }
        for i in 0..100 {
            let _ = wrr.pick().await;
            wrr.note_orca_report(
                &tcp(1),
                &report(if i % 2 == 0 { 0.9 } else { 0.1 }, 100.0),
                false,
            )
            .await;
        }
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
        tokio::time::advance(Duration::from_millis(99)).await;
        let _ = wrr.pick().await;
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
        tokio::time::advance(Duration::from_millis(1)).await;
        let mut hit = 0;
        for _ in 0..60 {
            if matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(1)) {
                hit += 1;
            }
        }
        assert!(
            (49..=51).contains(&hit),
            "expected five of six picks, got {hit}/60"
        );
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
        wrr.note_health(&tcp(1), super::HealthSignal::Unhealthy)
            .await;
        for _ in 0..60 {
            assert!(matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(2)));
        }
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 3);
        wrr.note_health_gone(&tcp(1)).await;
        let _ = wrr.pick().await;
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 4);
    }

    #[tokio::test(start_paused = true)]
    async fn expired_backoff_rejoins_before_the_next_weight_refresh() {
        let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
            weight_update_period: Duration::from_secs(120),
            ..fast_config()
        });
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_failure(&tcp(1), down()).await;
        for _ in 0..20 {
            assert!(matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(2)));
        }
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
        tokio::time::advance(Duration::from_secs(3)).await;
        let a = wrr.pick().await;
        let b = wrr.pick().await;
        assert!(matches!((a,b),(Pick::Use(first),Pick::Use(second)) if first!=second));
        assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
    }
    #[tokio::test(start_paused = true)]
    async fn returning_endpoint_blacks_out_its_stale_report_until_a_fresh_one_matures() {
        let blackout = Duration::from_secs(2);
        let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
            blackout_period: blackout,
            ..fast_config()
        });
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), false)
            .await;
        tokio::time::advance(blackout).await;
        assert_eq!(wrr.weights_snapshot().await[0].1, 200.0);
        wrr.note_failure(&tcp(1), down()).await;
        wrr.note_success(&tcp(1)).await;
        tokio::time::advance(blackout).await;
        assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
        wrr.note_orca_report(&tcp(1), &report(1.0, 100.0), false)
            .await;
        assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
        tokio::time::advance(blackout).await;
        assert_eq!(wrr.weights_snapshot().await[0].1, 100.0);
    }

    #[tokio::test]
    async fn blackout_holds_new_weights() {
        let config = WeightedRoundRobinConfig {
            blackout_period: Duration::from_secs(60),
            weight_update_period: Duration::from_millis(100),
            ..WeightedRoundRobinConfig::default()
        };
        let wrr = WeightedRoundRobin::with_config(config);
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
            .await;
        wrr.note_orca_report(&tcp(2), &report(0.1, 100.0), false)
            .await;
        // Blacked out: both read 0, so picks split evenly.
        for (_, weight) in wrr.weights_snapshot().await {
            assert_eq!(weight, 0.0);
        }
        let mut seen = [0u32; 2];
        for _ in 0..20 {
            match wrr.pick().await {
                Pick::Use(a) if a == tcp(1) => seen[0] += 1,
                Pick::Use(a) if a == tcp(2) => seen[1] += 1,
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert_eq!(seen, [10, 10]);
    }

    #[tokio::test]
    async fn per_call_ignored_while_oob_enabled() {
        let config = WeightedRoundRobinConfig {
            enable_oob_load_report: true,
            blackout_period: Duration::ZERO,
            ..WeightedRoundRobinConfig::default()
        };
        let wrr = WeightedRoundRobin::with_config(config);
        wrr.update(vec![tcp(1)]).await;
        wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), false)
            .await;
        assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
        wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), true)
            .await;
        assert!(wrr.weights_snapshot().await[0].1 > 0.0);
        let stats = wrr.stats().await;
        assert_eq!(stats.reports_accepted, 1);
        assert_eq!(stats.reports_ignored, 1);
    }

    #[tokio::test]
    async fn error_penalty_downweights_errors() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        let mut err = report(0.5, 100.0);
        err.set_eps(50.0);
        wrr.note_orca_report(&tcp(1), &err, false).await;
        wrr.note_orca_report(&tcp(2), &report(0.5, 100.0), false)
            .await;
        // Penalty 1.0: endpoint 1 utilization doubles (0.5 + 50/100),
        // so it weighs half of endpoint 2.
        let snap = wrr.weights_snapshot().await;
        assert!((snap[0].1 * 2.0 - snap[1].1).abs() < 1e-6, "snap: {snap:?}");
    }

    #[tokio::test]
    async fn unhealthy_leaves_scheduler_and_rejoins() {
        use super::HealthSignal;
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_health(&tcp(1), HealthSignal::Unhealthy).await;
        for _ in 0..6 {
            assert!(matches!(wrr.pick().await, Pick::Use(a) if a == tcp(2)));
        }
        wrr.note_health(&tcp(1), HealthSignal::Healthy).await;
        let mut seen = false;
        for _ in 0..10 {
            if matches!(wrr.pick().await, Pick::Use(a) if a == tcp(1)) {
                seen = true;
            }
        }
        assert!(seen, "healthy address rejoins the scheduler");
    }

    #[tokio::test]
    async fn failure_backs_off_then_rejoins() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1), tcp(2)]).await;
        wrr.note_failure(&tcp(1), down()).await;
        for _ in 0..6 {
            assert!(matches!(wrr.pick().await, Pick::Use(a) if a == tcp(2)));
        }
    }

    async fn select(wrr: &std::sync::Arc<WeightedRoundRobin>) -> super::super::CallReports {
        let mut selection = super::super::Selection::default();
        let pick = wrr.pick_tracked(Some(&mut selection)).await;
        assert!(matches!(pick, Pick::Use(addr) if addr == tcp(1)));
        selection.reports
    }

    #[tokio::test]
    async fn per_call_reports_stay_with_the_original_membership() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1)]).await;
        let old = select(&wrr).await.weighted.expect("old target");
        let sample = report(0.5, 5.0);
        wrr.update(Vec::new()).await;
        assert!(!old.record(&sample).await);
        wrr.update(vec![tcp(1)]).await;
        let current = select(&wrr).await.weighted.expect("new target");
        assert!(!old.record(&sample).await);
        wrr.update(vec![tcp(2), tcp(1)]).await;
        assert!(current.record(&sample).await);
        let stats = wrr.stats().await;
        assert_eq!((stats.reports_accepted, stats.reports_ignored), (1, 2));
    }

    #[tokio::test]
    async fn stale_oob_pump_cannot_overwrite_or_release_its_successor() {
        let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
            enable_oob_load_report: true,
            ..fast_config()
        });
        wrr.update(vec![tcp(1)]).await;
        let (_, old) = select(&wrr).await.take_oob().expect("old pump");
        let retired = std::sync::Arc::downgrade(&old.member);
        assert!(select(&wrr).await.take_oob().is_none());
        wrr.update(Vec::new()).await;
        wrr.update(vec![tcp(1)]).await;
        let (_, current) = select(&wrr).await.take_oob().expect("new pump");
        let sample = report(0.5, 5.0);
        assert!(!old.publish(&sample).await);
        drop(old);
        assert!(retired.upgrade().is_none());
        assert!(select(&wrr).await.take_oob().is_none());
        assert!(current.publish(&sample).await);
        let pump = tokio::spawn(async move {
            let _lease = current;
            std::future::pending::<()>().await;
        });
        pump.abort();
        assert!(pump.await.expect_err("aborted").is_cancelled());
        assert!(select(&wrr).await.take_oob().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn silent_oob_pumps_stop_when_the_member_or_child_is_removed() {
        let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
            enable_oob_load_report: true,
            ..fast_config()
        });
        wrr.update(vec![tcp(1)]).await;
        let (_, current) = select(&wrr).await.take_oob().expect("pump");
        let pump = tokio::spawn(async move { current.retired().await });
        wrr.update(vec![tcp(2), tcp(1)]).await;
        tokio::task::yield_now().await;
        assert!(!pump.is_finished());
        wrr.update(vec![tcp(2)]).await;
        tokio::time::timeout(Duration::from_secs(1), pump)
            .await
            .expect("membership removal wakes pump")
            .expect("pump exits");

        // A selection may still be waiting to dial at retirement.
        wrr.update(vec![tcp(1)]).await;
        let (_, delayed) = select(&wrr).await.take_oob().expect("replacement");
        drop(wrr);
        tokio::time::timeout(Duration::from_secs(1), delayed.retired())
            .await
            .expect("a delayed pump notices the dropped child");
    }

    #[tokio::test]
    async fn oob_slot_claims_once() {
        let wrr = WeightedRoundRobin::with_config(fast_config());
        wrr.update(vec![tcp(1)]).await;
        assert!(wrr.note_oob_started(&tcp(1)).await);
        assert!(!wrr.note_oob_started(&tcp(1)).await);
        wrr.note_oob_gone(&tcp(1)).await;
        assert!(wrr.note_oob_started(&tcp(1)).await);
        assert!(!wrr.note_oob_started(&tcp(9)).await);
    }
}
