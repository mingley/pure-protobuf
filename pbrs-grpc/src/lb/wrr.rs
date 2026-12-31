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

use super::backoff::DialBackoffs;
use super::{HealthSignal, LbPolicyFactory, Pick, Readiness, register_lb_policy_factory};
use crate::orca::OrcaLoadReport;
use crate::resolver::ResolvedAddress;
use crate::service_config::WeightedRoundRobinConfig;
use crate::short_lock::Mutex;
use crate::status::Status;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::watch;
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
    /// Failed dials and their retry deadlines.
    backoffs: DialBackoffs<ResolvedAddress>,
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

impl State {
    /// A58 restarts blackout when an endpoint returns to READY.
    fn restart_blackout(&mut self, addr: &ResolvedAddress) {
        let Some(weight) = self.weights.get_mut(addr) else {
            return;
        };
        if weight.non_empty_since.take().is_some() {
            self.scheduler = None;
        }
    }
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
                backoffs: DialBackoffs::new(),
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
        state.backoffs.retain(|addr| weights.contains_key(addr));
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
        selection: Option<&mut super::Selection<'_>>,
    ) -> Pick {
        let mut state = self.state.lock().await;
        let pick = self.pick_locked(&mut state);
        if let (Some(selection), Pick::Use(addr)) = (selection, &pick) {
            selection.reports.weighted = self.target(&state, addr);
        }
        pick
    }

    fn target(self: &Arc<Self>, state: &State, addr: &ResolvedAddress) -> Option<ReportTarget> {
        state.weights.get(addr).map(|weight| ReportTarget {
            policy: Arc::clone(self),
            member: Arc::clone(&weight.member),
        })
    }

    /// Weigh a call to an address that a session asked for.
    #[cfg(feature = "xds")]
    pub(super) async fn claim(
        self: &Arc<Self>,
        addr: &ResolvedAddress,
        selection: &mut super::Selection<'_>,
    ) {
        selection.reports.weighted = self.target(&*self.state.lock().await, addr);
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
        let retry_at = state.backoffs.next_retry(now, |addr| {
            if let Some(weight) = state.weights.get_mut(addr) {
                weight.non_empty_since = None;
            }
        });
        let ready: Vec<_> = state
            .addresses
            .iter()
            .filter(|addr| {
                state.backoffs.ready(addr, now)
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
                .any(|addr| state.backoffs.ready(addr, now) && !state.unhealthy.contains(addr))
            {
                return Pick::Wait;
            }
            return state.last_error.clone().map_or(Pick::Wait, Pick::Fail);
        }
        if crate::metrics::recording() {
            self.report_schedule(state, &ready, now);
        }
        let weights = self.effective_weights(state, &ready, now);
        let mut schedule = StaticStride::new(&weights);
        // Keep fractional service across refreshes. Re-randomizing each
        // interval biases sparse traffic toward the heaviest member.
        if let Some(old) = state.scheduler.take().filter(|old| old.members == ready) {
            schedule.next = old.schedule.next;
            for (stride, previous) in schedule.strides.iter_mut().zip(old.schedule.strides) {
                stride.phase = previous.phase;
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

    /// Tell metrics about the weights that a new schedule starts from (A78).
    #[cold]
    fn report_schedule(&self, state: &mut State, ready: &[ResolvedAddress], now: Instant) {
        let (mut not_yet_usable, mut stale) = (0, 0);
        let mut weights = Vec::with_capacity(ready.len());
        let expiration = self.config.weight_expiration_period;
        for addr in ready {
            let entry = state.weights.get_mut(addr);
            let old = entry
                .as_ref()
                .and_then(|entry| entry.last_updated)
                .is_some_and(|at| now.duration_since(at) >= expiration);
            let weight = entry.map_or(0.0, |entry| {
                entry.get(now, self.config.blackout_period, expiration)
            });
            if old {
                stale += 1;
            } else if weight == 0.0 {
                not_yet_usable += 1;
            }
            weights.push(weight);
        }
        let event = crate::metrics::Event::Schedule {
            fallback: weights.iter().filter(|weight| **weight > 0.0).count() < 2,
            weights: &weights,
            not_yet_usable,
            stale,
        };
        crate::metrics::from_policy(ready.first(), &event);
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

    /// A successful dial installs a new transport, including after an
    /// idle close where the previous connection had no recorded failure.
    pub async fn note_success(&self, addr: &ResolvedAddress) {
        let mut state = self.state.lock().await;
        if state.backoffs.clear(addr) {
            state.scheduler = None;
        }
        state.restart_blackout(addr);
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
            state.restart_blackout(addr);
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
            if signal == HealthSignal::Healthy {
                state.restart_blackout(addr);
            }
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
        if !state.weights.contains_key(addr) {
            return;
        }
        state.backoffs.failed(addr);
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
            state.backoffs.ready(addr, now)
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
mod tests;
