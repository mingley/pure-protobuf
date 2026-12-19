//! Open-loop and closed-loop load generation for gRPC transport benchmarks.
//!
//! Provides offered load injection without coordinated omission by decoupling
//! scheduled arrival times from server response times, per `docs/benchmark-contract.md`
//! Section 4.
//!
//! Supports:
//! - Closed-loop concurrency (fixed in-flight calls)
//! - Open-loop constant rate (paced at fixed 1/lambda intervals)
//! - Open-loop Poisson arrival schedules (exponential inter-arrival with seedable PRNG)
//! - Tracking scheduled start time vs actual issue time (scheduling lag)
//! - Tracking timeouts, unstarted calls, rejected calls (queue overflow), and unfinished requests
//! - Bounded in-flight queue to prevent unbounded memory growth on server stalls

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    missing_docs,
    reason = "bench load generator"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;
#[expect(
    clippy::disallowed_types,
    reason = "benchmark sample locks are synchronous; no guard crosses an await"
)]
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, TryAcquireError};
use tokio::task::JoinSet;

use crate::report::{LatencyDistribution, RpcMetrics, SchedulingLagNanos};

#[path = "load/offers.rs"]
mod offers;
#[path = "load/overflow.rs"]
mod overflow;
pub(crate) const MAX_TRACE_OFFERS: usize = 4096;

// Allow an ordinary late timer wake to finish the schedule. Bound the extra
// work after the window even for an overloaded generator at nanosecond rates.
const MAX_LATE_OFFERS: usize = 4096;

/// Seedable 64-bit SplitMix64 pseudo-random number generator for deterministic Poisson arrivals.
#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    /// Create a new PRNG with a 64-bit seed.
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Generate the next pseudo-random 64-bit integer.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    /// Generate the next pseudo-random `f64` in the half-open interval `(0.0, 1.0]`.
    pub fn next_f64(&mut self) -> f64 {
        // Use upper 53 bits + 1 to guarantee non-zero (so ln(u) is finite)
        let bits = (self.next_u64() >> 11) + 1;
        bits as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Sample an exponential distribution with parameter `rate_qps` (mean interval = 1.0 / rate_qps).
    /// Returns the inter-arrival interval in nanoseconds.
    pub fn next_exponential_nanos(&mut self, rate_qps: f64) -> u64 {
        assert!(rate_qps > 0.0, "rate_qps must be strictly positive");
        let u = self.next_f64();
        let secs = -u.ln() / rate_qps;
        let nanos = (secs * 1_000_000_000.0).round();
        if nanos <= 0.0 {
            1
        } else if nanos > u64::MAX as f64 {
            u64::MAX
        } else {
            nanos as u64
        }
    }
}

/// Mode of arrival schedule distribution for the load generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LoadDistribution {
    /// Closed-loop: client workers wait for response before issuing next request.
    Closed,
    /// Open-loop with constant inter-arrival pacing (1/lambda).
    Constant,
    /// Open-loop with Poisson arrival process (exponential inter-arrival times).
    Poisson,
}

impl FromStr for LoadDistribution {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "closed" | "closed-loop" | "closed_loop" => Ok(Self::Closed),
            "constant" | "open-constant" | "open_constant" | "paced" => Ok(Self::Constant),
            "poisson" | "open-poisson" | "open_poisson" => Ok(Self::Poisson),
            other => Err(format!(
                "unknown load distribution '{other}': expected closed, constant, or poisson"
            )),
        }
    }
}

impl fmt::Display for LoadDistribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => write!(f, "closed"),
            Self::Constant => write!(f, "constant"),
            Self::Poisson => write!(f, "poisson"),
        }
    }
}

/// Error classification for benchmark RPC calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcCallError {
    /// gRPC status code error (e.g., "UNAVAILABLE", "RESOURCE_EXHAUSTED").
    Status(String),
    /// Call deadline/timeout exceeded.
    Timeout,
    /// Call rejected due to bounded in-flight queue overflow.
    QueueOverflow,
    /// Call remained unfinished at end of measurement and drain period.
    Unfinished,
    /// Other transport or execution error.
    Other(String),
}

impl RpcCallError {
    /// Canonical status code string representation.
    pub fn code_name(&self) -> String {
        match self {
            Self::Status(s) => s.clone(),
            Self::Timeout => "DEADLINE_EXCEEDED".to_string(),
            Self::QueueOverflow => "QUEUE_OVERFLOW".to_string(),
            Self::Unfinished => "UNFINISHED".to_string(),
            Self::Other(s) => s.clone(),
        }
    }
}

impl From<String> for RpcCallError {
    fn from(s: String) -> Self {
        Self::Other(s)
    }
}

impl From<&str> for RpcCallError {
    fn from(s: &str) -> Self {
        Self::Other(s.to_string())
    }
}

/// Configuration for the benchmark load generator.
#[derive(Debug, Clone)]
pub struct LoadConfig {
    /// Arrival schedule distribution.
    pub distribution: LoadDistribution,
    /// Target rate in queries per second (QPS). Required for Constant and Poisson.
    pub rate_qps: Option<f64>,
    /// Concurrency level (number of in-flight worker loops) for closed-loop testing.
    pub concurrency: usize,
    /// Maximum in-flight RPCs allowed before rejecting new requests (queue overflow).
    pub max_in_flight: usize,
    /// Random seed for Poisson arrival generation.
    pub seed: u64,
    /// Duration of the measurement window.
    pub duration: Duration,
    /// Optional per-RPC timeout.
    pub timeout: Option<Duration>,
    /// Drain period to wait for in-flight requests to complete after duration expires.
    pub drain_timeout: Duration,
    /// Optional cap on maximum calls to schedule (useful for bounded count tests).
    pub max_calls: Option<u64>,
    /// Retain per-call latency and scheduling samples for the returned report.
    pub collect_samples: bool,
}

impl Default for LoadConfig {
    fn default() -> Self {
        Self {
            distribution: LoadDistribution::Closed,
            rate_qps: None,
            concurrency: 1,
            max_in_flight: 1000,
            seed: 0x5eed_2026_0918,
            duration: Duration::from_secs(5),
            timeout: Some(Duration::from_secs(5)),
            drain_timeout: Duration::from_secs(2),
            max_calls: None,
            collect_samples: true,
        }
    }
}

impl LoadConfig {
    /// Configure closed-loop load with fixed concurrency.
    pub fn closed(concurrency: usize, duration: Duration) -> Self {
        Self {
            distribution: LoadDistribution::Closed,
            concurrency: concurrency.max(1),
            duration,
            ..Default::default()
        }
    }

    /// Configure open-loop constant rate load.
    pub fn open_constant(rate_qps: f64, duration: Duration) -> Self {
        Self {
            distribution: LoadDistribution::Constant,
            rate_qps: Some(rate_qps),
            duration,
            ..Default::default()
        }
    }

    /// Configure open-loop Poisson arrival load with explicit seed.
    pub fn open_poisson(rate_qps: f64, seed: u64, duration: Duration) -> Self {
        Self {
            distribution: LoadDistribution::Poisson,
            rate_qps: Some(rate_qps),
            seed,
            duration,
            ..Default::default()
        }
    }

    /// Set closed-loop worker count or the open-loop admission cap.
    pub fn with_max_in_flight(mut self, cap: usize) -> Self {
        self.max_in_flight = cap.max(1);
        if self.distribution == LoadDistribution::Closed {
            self.concurrency = self.max_in_flight;
        }
        self
    }

    /// Set per-call timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Let a caller account for its own per-RPC timeout instead of dropping its future here.
    pub fn without_timeout(mut self) -> Self {
        self.timeout = None;
        self
    }

    /// Set drain timeout.
    pub fn with_drain_timeout(mut self, timeout: Duration) -> Self {
        self.drain_timeout = timeout;
        self
    }

    /// Set maximum number of calls to schedule.
    pub fn with_max_calls(mut self, max: u64) -> Self {
        self.max_calls = Some(max);
        self
    }

    /// Keep aggregate counts but avoid retaining an unbounded raw sample vector.
    pub fn without_raw_samples(mut self) -> Self {
        self.collect_samples = false;
        self
    }
}

/// Execution outcome and measurement record from a [`LoadGenerator`] run.
#[derive(Debug, Clone)]
pub struct LoadRecord {
    pub distribution: LoadDistribution,
    /// Total number of RPC calls offered by the arrival schedule.
    pub offered_calls: u64,
    /// Total number of RPC calls dispatched into the transport pipeline.
    pub dispatched_calls: u64,
    /// Total number of RPC calls that completed (either success or failure).
    pub completed_calls: u64,
    /// Number of RPC calls completed successfully.
    pub successful_calls: u64,
    /// Number of RPC calls that failed (including timeouts and errors).
    pub failed_calls: u64,
    /// Number of RPC calls that timed out before receiving a response.
    pub timed_out_calls: u64,
    /// Number of offered calls rejected due to bounded in-flight queue overflow.
    pub rejected_calls: u64,
    /// Number of offered calls that were never started (rejected or unstarted at stop).
    pub unstarted_calls: u64,
    /// Number of dispatched calls that remained unfinished when the measurement and drain window ended.
    pub unfinished_calls: u64,
    /// Scheduling lag measurements in nanoseconds (T_actual - T_sched).
    pub scheduling_lags_nanos: Vec<u64>,
    /// Service latency measurements in nanoseconds (T_complete - T_actual).
    pub service_latencies_nanos: Vec<u64>,
    /// End-to-end latency measurements in nanoseconds (T_complete - T_sched) including scheduling lag.
    pub e2e_latencies_nanos: Vec<u64>,
    /// Wall-clock time from the start of the measured schedule through bounded drain.
    pub duration: Duration,
    /// First due offset skipped when the generator exhausted its late offer budget.
    /// In this case counters describe a prefix and the run cannot be scored.
    pub(crate) first_unoffered_ns: Option<u64>,
    /// Optional prefix of the constant-rate schedule, excluded from comparison metrics.
    pub(crate) offer_trace: Option<Box<offers::OfferTrace>>,
    /// Breakdown of error status codes.
    pub status_errors: BTreeMap<String, u64>,
}

impl LoadRecord {
    /// Convert to canonical [`RpcMetrics`] for benchmark reports.
    pub fn to_rpc_metrics(&self) -> RpcMetrics {
        let mut m = RpcMetrics::new(
            self.dispatched_calls,
            self.successful_calls,
            self.failed_calls,
            self.duration.as_nanos().min(u64::MAX as u128) as u64,
        );
        m.first_unoffered_ns = self.first_unoffered_ns;
        m.offered_rpcs = Some(self.offered_calls);
        m.dispatched_rpcs = Some(self.dispatched_calls);
        m.completed_rpcs = Some(self.completed_calls);
        m.unstarted_rpcs = Some(self.unstarted_calls);
        m.unfinished_rpcs = Some(self.unfinished_calls);
        m.queue_overflows = Some(self.rejected_calls);
        m.timeouts = Some(self.timed_out_calls);
        m.status_errors = self.status_errors.clone();
        m.scheduling_lag_nanos = SchedulingLagNanos::from_samples(&self.scheduling_lags_nanos);
        m.e2e_latency_nanos = self.e2e_latency_distribution();
        m.service_latency_nanos = self.service_latency_distribution();
        m
    }

    /// Require a nonempty run in which every offered call completed successfully.
    /// Failed runs still have useful diagnostics; callers should save them first.
    pub fn require_success(&self) -> Result<(), String> {
        if let Some(due) = self.first_unoffered_ns {
            return Err(format!(
                "incomplete open-loop schedule: first omitted arrival at {due} ns after {MAX_LATE_OFFERS} late offers"
            ));
        }
        if self.successful_calls > 0
            && self.offered_calls == self.dispatched_calls
            && self.dispatched_calls == self.completed_calls
            && self.completed_calls == self.successful_calls
            && self.failed_calls == 0
            && self.timed_out_calls == 0
            && self.rejected_calls == 0
            && self.unstarted_calls == 0
            && self.unfinished_calls == 0
            && self.status_errors.is_empty()
        {
            return Ok(());
        }
        Err(format!(
            "load run failed: offered={} dispatched={} completed={} successful={} failed={} timed_out={} rejected={} unstarted={} unfinished={}",
            self.offered_calls,
            self.dispatched_calls,
            self.completed_calls,
            self.successful_calls,
            self.failed_calls,
            self.timed_out_calls,
            self.rejected_calls,
            self.unstarted_calls,
            self.unfinished_calls,
        ))
    }

    /// Compute statistical summary of scheduling lag.
    pub fn scheduling_lag_summary(&self) -> Option<SchedulingLagNanos> {
        SchedulingLagNanos::from_samples(&self.scheduling_lags_nanos)
    }

    /// Compute end-to-end latency distribution (accounting for coordinated omission).
    pub fn e2e_latency_distribution(&self) -> Option<LatencyDistribution> {
        LatencyDistribution::from_samples(&self.e2e_latencies_nanos)
    }

    /// Compute service latency distribution (excluding scheduling lag).
    pub fn service_latency_distribution(&self) -> Option<LatencyDistribution> {
        LatencyDistribution::from_samples(&self.service_latencies_nanos)
    }
}

#[expect(
    clippy::disallowed_types,
    reason = "benchmark sample locks preserve atomic sample commit before in-flight release; no guard crosses an await"
)]
struct GeneratorState {
    collect_samples: bool,
    offered_calls: AtomicU64,
    dispatched_calls: AtomicU64,
    completed_calls: AtomicU64,
    successful_calls: AtomicU64,
    failed_calls: AtomicU64,
    timed_out_calls: AtomicU64,
    rejected_calls: AtomicU64,
    unstarted_calls: AtomicU64,
    unfinished_calls: AtomicU64,
    active_in_flight: AtomicUsize,
    scheduling_lags: Mutex<Vec<u64>>,
    service_latencies: Mutex<Vec<u64>>,
    e2e_latencies: Mutex<Vec<u64>>,
    status_errors: Mutex<BTreeMap<String, u64>>,
}

impl GeneratorState {
    #[expect(
        clippy::disallowed_types,
        reason = "construct synchronous benchmark sample locks without changing instrumentation"
    )]
    fn new(collect_samples: bool) -> Self {
        Self {
            collect_samples,
            offered_calls: AtomicU64::new(0),
            dispatched_calls: AtomicU64::new(0),
            completed_calls: AtomicU64::new(0),
            successful_calls: AtomicU64::new(0),
            failed_calls: AtomicU64::new(0),
            timed_out_calls: AtomicU64::new(0),
            rejected_calls: AtomicU64::new(0),
            unstarted_calls: AtomicU64::new(0),
            unfinished_calls: AtomicU64::new(0),
            active_in_flight: AtomicUsize::new(0),
            scheduling_lags: Mutex::new(Vec::new()),
            service_latencies: Mutex::new(Vec::new()),
            e2e_latencies: Mutex::new(Vec::new()),
            status_errors: Mutex::new(BTreeMap::new()),
        }
    }

    fn record_status_error(&self, code: &str, count: u64) {
        let mut errs = self.status_errors.lock().unwrap();
        *errs.entry(code.to_string()).or_insert(0) += count;
    }

    fn record_scheduling_lag(
        &self,
        scheduled: Instant,
        observer: &impl offers::TaskObserver,
    ) -> Instant {
        let actual = Instant::now();
        // Mark the start before waiting for the histogram lock.
        observer.started(actual);
        let nanos = actual
            .saturating_duration_since(scheduled)
            .as_nanos()
            .min(u64::MAX as u128) as u64;
        if self.collect_samples {
            self.scheduling_lags.lock().unwrap().push(nanos);
        }
        actual
    }

    fn record_call_outcome(
        &self,
        t_sched: Instant,
        t_actual: Instant,
        res: Result<(), RpcCallError>,
        timed_out: bool,
        call_timeout: Option<Duration>,
        observer: impl offers::TaskObserver,
    ) {
        self.completed_calls.fetch_add(1, Ordering::Relaxed);

        let finished = self.collect_samples.then(Instant::now);
        observer.finished(finished, &res);
        if let Some(t_finish) = finished {
            let service_nanos = if timed_out {
                call_timeout
                    .map(|t| t.as_nanos().min(u64::MAX as u128) as u64)
                    .unwrap_or_else(|| {
                        t_finish
                            .saturating_duration_since(t_actual)
                            .as_nanos()
                            .min(u64::MAX as u128) as u64
                    })
            } else {
                t_finish
                    .saturating_duration_since(t_actual)
                    .as_nanos()
                    .min(u64::MAX as u128) as u64
            };

            let e2e_nanos = if timed_out {
                let base = call_timeout
                    .map(|t| t.as_nanos().min(u64::MAX as u128) as u64)
                    .unwrap_or_else(|| {
                        t_finish
                            .saturating_duration_since(t_actual)
                            .as_nanos()
                            .min(u64::MAX as u128) as u64
                    });
                let lag = t_actual
                    .saturating_duration_since(t_sched)
                    .as_nanos()
                    .min(u64::MAX as u128) as u64;
                base.saturating_add(lag)
            } else {
                t_finish
                    .saturating_duration_since(t_sched)
                    .as_nanos()
                    .min(u64::MAX as u128) as u64
            };

            // Raw-sample benchmark reports retain all completed/timed-out calls.
            self.service_latencies.lock().unwrap().push(service_nanos);
            self.e2e_latencies.lock().unwrap().push(e2e_nanos);
        }

        if timed_out || matches!(&res, Err(RpcCallError::Timeout)) {
            self.timed_out_calls.fetch_add(1, Ordering::Relaxed);
            self.failed_calls.fetch_add(1, Ordering::Relaxed);
            self.record_status_error("DEADLINE_EXCEEDED", 1);
        } else {
            match res {
                Ok(()) => {
                    self.successful_calls.fetch_add(1, Ordering::Relaxed);
                }
                Err(err) => {
                    self.failed_calls.fetch_add(1, Ordering::Relaxed);
                    self.record_status_error(&err.code_name(), 1);
                }
            }
        }
        // Drain must not observe a free slot before its outcome is recorded.
        self.active_in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Optional per-run samples for the first validated message on a response stream.
#[derive(Clone, Debug, Default)]
#[expect(
    clippy::disallowed_types,
    reason = "first-reply sample collection uses short synchronous lock scopes"
)]
pub(crate) struct FirstResponseSamples(Arc<Mutex<Vec<u64>>>);

impl FirstResponseSamples {
    pub(crate) fn record(self, latency: Duration) {
        let elapsed = latency.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.0.lock().unwrap().push(elapsed);
    }

    pub(crate) fn summary(&self) -> (usize, Option<LatencyDistribution>) {
        let samples = self.0.lock().unwrap();
        (samples.len(), LatencyDistribution::from_samples(&samples))
    }
}

/// Load generator driving closed-loop and open-loop benchmark workloads.
#[derive(Debug, Clone)]
pub struct LoadGenerator {
    cfg: LoadConfig,
    pub(crate) first_responses: Option<FirstResponseSamples>,
    pub(crate) warmup_rpcs: u32,
    pub(crate) trace_offers: usize,
    pub(crate) trace_overflow: bool,
}

fn reap_finished_calls(handles: &mut JoinSet<()>) {
    while let Some(result) = handles.try_join_next() {
        result.expect("open-loop load task failed");
    }
}

impl LoadGenerator {
    /// Create a load generator with the given configuration.
    pub fn new(cfg: LoadConfig) -> Self {
        Self {
            cfg,
            first_responses: None,
            warmup_rpcs: 0,
            trace_offers: 0,
            trace_overflow: false,
        }
    }

    /// Execute the load benchmark against an async RPC invocation closure.
    /// Dropping this future aborts its owned RPC tasks; a normal run joins them.
    pub async fn run<F, Fut>(&self, invoke: F) -> LoadRecord
    where
        F: Fn() -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
    {
        self.run_with_rejections(invoke, || {}).await
    }

    async fn warm_up<F, Fut>(&self, invoke: F) -> Result<(), String>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<(), RpcCallError>>,
    {
        for index in 1..=self.warmup_rpcs {
            let call = invoke();
            let outcome = match self.cfg.timeout {
                Some(limit) => tokio::time::timeout(limit, call)
                    .await
                    .unwrap_or(Err(RpcCallError::Timeout)),
                None => call.await,
            };
            outcome.map_err(|error| {
                format!(
                    "warmup RPC {index}/{} failed: {}",
                    self.warmup_rpcs,
                    error.code_name()
                )
            })?;
        }
        Ok(())
    }

    /// Drive the CLI workload on its connected client, including opt-in warmup.
    pub(crate) async fn run_load<F, Fut>(&self, invoke: F) -> Result<LoadRecord, String>
    where
        F: Fn() -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
    {
        self.warm_up(&invoke).await?;
        Ok(self.run(invoke).await)
    }

    /// Supply a one-shot first-reply observation using the same scheduled start as end-to-end latency.
    pub(crate) async fn run_server_stream<F, Fut>(&self, invoke: F) -> Result<LoadRecord, String>
    where
        F: Fn(Option<(FirstResponseSamples, Instant)>) -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
    {
        self.warm_up(|| invoke(None)).await?;
        let Some(samples) = self.first_responses.clone() else {
            return Ok(self.run(move || invoke(None)).await);
        };
        if self.trace_overflow {
            let mut trace = offers::Recorder::new(self.trace_offers, self.cfg.max_in_flight);
            let mut capture = overflow::Capture::new(self.cfg.max_in_flight, samples);
            let mut record = self
                .run_open_loop(
                    move |t, p: &overflow::Permit| invoke(Some((p.replies.clone(), t))),
                    &|_| {},
                    |start, due, gate| capture.admit(&mut trace, start, due, gate),
                )
                .await;
            let mut trace = trace.finish(record.offered_calls);
            trace.first_overflow = capture.finish();
            record.offer_trace = Some(Box::new(trace));
            return Ok(record);
        }
        Ok(self
            .run_scheduled_with_rejections(
                move |scheduled| invoke(Some((samples.clone(), scheduled))),
                |_| {},
            )
            .await)
    }

    /// Run while notifying the caller about each offered call rejected before dispatch.
    pub async fn run_with_rejections<F, Fut, R>(&self, invoke: F, on_rejection: R) -> LoadRecord
    where
        F: Fn() -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
        R: Fn() + Send + Sync,
    {
        self.run_scheduled_with_rejections(move |_| invoke(), move |_| on_rejection())
            .await
    }

    /// Run with each call's predetermined arrival time, including rejected calls.
    /// Observers can measure completion relative to the schedule instead of dispatch.
    /// Open-loop callbacks construct their future at admission, before spawning,
    /// so observers also see admitted tasks cancelled before their first poll.
    pub async fn run_scheduled_with_rejections<F, Fut, R>(
        &self,
        invoke: F,
        on_rejection: R,
    ) -> LoadRecord
    where
        F: Fn(Instant) -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
        R: Fn(Instant) + Send + Sync,
    {
        match self.cfg.distribution {
            LoadDistribution::Closed => self.run_closed_loop(invoke).await,
            LoadDistribution::Constant if self.trace_offers > 0 => {
                let mut trace = offers::Recorder::new(self.trace_offers, self.cfg.max_in_flight);
                let mut record = self
                    .run_open_loop(
                        move |t, _| invoke(t),
                        &on_rejection,
                        |start, due, gate| trace.admit(start, due, gate),
                    )
                    .await;
                record.offer_trace = Some(Box::new(trace.finish(record.offered_calls)));
                record
            }
            // Select once per run. The ordinary path has no extra clock reads,
            // semaphore queries, allocations or task state for diagnostics.
            LoadDistribution::Constant | LoadDistribution::Poisson => {
                self.run_open_loop(
                    move |t, _| invoke(t),
                    &on_rejection,
                    |_, _, gate| (gate.clone().try_acquire_owned(), ()),
                )
                .await
            }
        }
    }

    async fn run_closed_loop<F, Fut>(&self, invoke: F) -> LoadRecord
    where
        F: Fn(Instant) -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
    {
        let state = Arc::new(GeneratorState::new(self.cfg.collect_samples));
        let running = Arc::new(AtomicBool::new(true));
        let start_time = Instant::now();
        let end_time = start_time + self.cfg.duration;

        let mut handles = JoinSet::new();
        for _ in 0..self.cfg.concurrency {
            let invoke = invoke.clone();
            let state = state.clone();
            let running = running.clone();
            let timeout = self.cfg.timeout;
            let max_calls = self.cfg.max_calls;

            handles.spawn(async move {
                while running.load(Ordering::Relaxed) {
                    if Instant::now() >= end_time {
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                    // Workers must reserve a count atomically. A separate
                    // load followed by fetch_add can dispatch beyond N.
                    let reserved = match max_calls {
                        Some(max) => {
                            let mut count = state.offered_calls.load(Ordering::Relaxed);
                            loop {
                                if count >= max {
                                    break false;
                                }
                                match state.offered_calls.compare_exchange_weak(
                                    count,
                                    count + 1,
                                    Ordering::Relaxed,
                                    Ordering::Relaxed,
                                ) {
                                    Ok(_) => break true,
                                    Err(actual) => count = actual,
                                }
                            }
                        }
                        None => {
                            state.offered_calls.fetch_add(1, Ordering::Relaxed);
                            true
                        }
                    };
                    if !reserved {
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                    let t_sched = Instant::now();
                    let t_actual = t_sched;
                    if state.collect_samples {
                        state.scheduling_lags.lock().unwrap().push(0);
                    }

                    state.dispatched_calls.fetch_add(1, Ordering::Relaxed);
                    state.active_in_flight.fetch_add(1, Ordering::SeqCst);

                    let fut = invoke(t_sched);
                    let (res, timed_out) = if let Some(t) = timeout {
                        match tokio::time::timeout(t, fut).await {
                            Ok(r) => (r, false),
                            Err(_) => (Err(RpcCallError::Timeout), true),
                        }
                    } else {
                        (fut.await, false)
                    };

                    state.record_call_outcome(t_sched, t_actual, res, timed_out, timeout, ());
                }
            });
        }

        // Wait for workers to finish
        while let Some(result) = handles.join_next().await {
            result.expect("closed-loop load worker failed");
        }

        self.drain_and_finalize(state, start_time, &mut handles)
            .await
    }

    async fn run_open_loop<F, Fut, R, A, S, P>(
        &self,
        invoke: F,
        on_rejection: &R,
        mut admit: A,
    ) -> LoadRecord
    where
        F: Fn(Instant, &P) -> Fut + Send + Sync + 'static + Clone,
        Fut: Future<Output = Result<(), RpcCallError>> + Send + 'static,
        R: Fn(Instant),
        A: FnMut(Instant, u64, &Arc<Semaphore>) -> (Result<P, TryAcquireError>, S),
        S: offers::TaskObserver + Send + 'static,
        P: Send + 'static,
    {
        let rate = self
            .cfg
            .rate_qps
            .expect("rate_qps is required for open-loop load");
        assert!(rate > 0.0, "rate_qps must be strictly positive");
        let period = ((1_000_000_000.0 / rate).round() as u64).max(1);
        let mut rng = SeededRng::new(self.cfg.seed);
        let state = Arc::new(GeneratorState::new(self.cfg.collect_samples));
        let semaphore = Arc::new(Semaphore::new(self.cfg.max_in_flight));
        let mut handles = JoinSet::new();
        let start_time = Instant::now();
        let end_time = start_time + self.cfg.duration;

        let mut scheduled_offset_nanos = 0u64;
        let mut late_offers = 0;
        let mut first_unoffered_ns = None;
        for index in 0..self.cfg.max_calls.unwrap_or(u64::MAX) {
            // Arrival times determine membership in [start, end). A late wake
            // must not silently erase the remaining calls from the denominator.
            let gap = match self.cfg.distribution {
                LoadDistribution::Constant if index == 0 => 0,
                LoadDistribution::Constant => period,
                LoadDistribution::Poisson => rng.next_exponential_nanos(rate),
                LoadDistribution::Closed => unreachable!(),
            };
            let Some(due) = scheduled_offset_nanos.checked_add(gap) else {
                break;
            };
            scheduled_offset_nanos = due;
            let offset = Duration::from_nanos(due);
            if offset >= self.cfg.duration {
                break;
            }

            reap_finished_calls(&mut handles);
            let t_sched = start_time + offset;
            let now = Instant::now();
            if t_sched > now {
                tokio::time::sleep(t_sched - now).await;
            }
            if Instant::now() >= end_time {
                if late_offers == MAX_LATE_OFFERS {
                    first_unoffered_ns = Some(due);
                    break;
                }
                late_offers += 1;
            }

            state.offered_calls.fetch_add(1, Ordering::Relaxed);
            let (permit, observer) = admit(start_time, due, &semaphore);
            match permit {
                Ok(permit) => {
                    state.dispatched_calls.fetch_add(1, Ordering::Relaxed);
                    state.active_in_flight.fetch_add(1, Ordering::SeqCst);

                    let fut = invoke(t_sched, &permit);
                    let state = state.clone();
                    let timeout = self.cfg.timeout;

                    handles.spawn(async move {
                        let _permit = permit;
                        let t_actual = state.record_scheduling_lag(t_sched, &observer);
                        let (res, timed_out) = if let Some(t) = timeout {
                            match tokio::time::timeout(t, fut).await {
                                Ok(r) => (r, false),
                                Err(_) => (Err(RpcCallError::Timeout), true),
                            }
                        } else {
                            (fut.await, false)
                        };

                        state.record_call_outcome(
                            t_sched, t_actual, res, timed_out, timeout, observer,
                        );
                    });
                }
                Err(_) => {
                    // Queue overflow! Do not spawn unbounded tasks
                    on_rejection(t_sched);
                    state.record_scheduling_lag(t_sched, &());
                    state.rejected_calls.fetch_add(1, Ordering::Relaxed);
                    state.unstarted_calls.fetch_add(1, Ordering::Relaxed);
                    state.record_status_error("QUEUE_OVERFLOW", 1);
                }
            }
        }

        let mut record = self
            .drain_and_finalize(state, start_time, &mut handles)
            .await;
        record.first_unoffered_ns = first_unoffered_ns;
        record
    }

    async fn drain_and_finalize(
        &self,
        state: Arc<GeneratorState>,
        start_time: Instant,
        handles: &mut JoinSet<()>,
    ) -> LoadRecord {
        // Drain on completion notifications. A polling interval would add
        // arbitrary latency to short runs, especially a single delayed RPC.
        let deadline = tokio::time::Instant::now() + self.cfg.drain_timeout;
        while !handles.is_empty() && tokio::time::Instant::now() < deadline {
            let Ok(Some(result)) = tokio::time::timeout_at(deadline, handles.join_next()).await
            else {
                break;
            };
            result.expect("open-loop load task failed");
        }

        // Settle all tasks before freezing counters so late calls cannot change the report.
        handles.abort_all();
        while let Some(result) = handles.join_next().await {
            if let Err(error) = result {
                assert!(error.is_cancelled(), "load task failed: {error}");
            }
        }

        // Successes include calls that finished after the last offer. Stop
        // their clock only once the same population is frozen.
        let duration = start_time.elapsed();

        // Account for any remaining in-flight requests that did not finish within the drain window
        let unfinished = state.active_in_flight.load(Ordering::SeqCst) as u64;
        if unfinished > 0 {
            state.unfinished_calls.store(unfinished, Ordering::Relaxed);
            state.failed_calls.fetch_add(unfinished, Ordering::Relaxed);
            state.record_status_error("UNFINISHED", unfinished);

            if state.collect_samples {
                let drain_nanos = self.cfg.drain_timeout.as_nanos().min(u64::MAX as u128) as u64;
                let mut e2e = state.e2e_latencies.lock().unwrap();
                let mut serv = state.service_latencies.lock().unwrap();
                for _ in 0..unfinished {
                    e2e.push(drain_nanos);
                    serv.push(drain_nanos);
                }
            }
        }

        LoadRecord {
            distribution: self.cfg.distribution,
            offered_calls: state.offered_calls.load(Ordering::Relaxed),
            dispatched_calls: state.dispatched_calls.load(Ordering::Relaxed),
            completed_calls: state.completed_calls.load(Ordering::Relaxed),
            successful_calls: state.successful_calls.load(Ordering::Relaxed),
            failed_calls: state.failed_calls.load(Ordering::Relaxed),
            timed_out_calls: state.timed_out_calls.load(Ordering::Relaxed),
            rejected_calls: state.rejected_calls.load(Ordering::Relaxed),
            unstarted_calls: state.unstarted_calls.load(Ordering::Relaxed),
            unfinished_calls: state.unfinished_calls.load(Ordering::Relaxed),
            scheduling_lags_nanos: state.scheduling_lags.lock().unwrap().clone(),
            service_latencies_nanos: state.service_latencies.lock().unwrap().clone(),
            e2e_latencies_nanos: state.e2e_latencies.lock().unwrap().clone(),
            duration,
            first_unoffered_ns: None,
            offer_trace: None,
            status_errors: state.status_errors.lock().unwrap().clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn application_warmup_counts_only_verified_measured_calls_and_first_replies() {
        let mut generator = LoadGenerator::new(
            LoadConfig::open_constant(1000.0, Duration::from_secs(2)).with_max_calls(3),
        );
        generator.warmup_rpcs = 2;
        let samples = FirstResponseSamples::default();
        generator.first_responses = Some(samples.clone());
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let record = generator
            .run_server_stream(move |sample| {
                let call = observed.fetch_add(1, Ordering::SeqCst);
                assert_eq!(sample.is_some(), call >= 2);
                async move {
                    if let Some((samples, start)) = sample {
                        samples.record(start.elapsed());
                    }
                    Ok(())
                }
            })
            .await
            .unwrap();
        record.require_success().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        assert_eq!(record.offered_calls, 3);
        assert_eq!(record.e2e_latencies_nanos.len(), 3);
        assert_eq!(samples.summary().0, 3);
    }

    #[tokio::test]
    async fn application_warmup_stops_at_first_unsuccessful_call() {
        let mut generator = LoadGenerator::new(LoadConfig::default());
        generator.warmup_rpcs = 3;
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let error = generator
            .run_load(move || {
                let call = observed.fetch_add(1, Ordering::SeqCst);
                async move {
                    if call == 1 {
                        return Err(RpcCallError::Other("payload mismatch".into()));
                    }
                    Ok(())
                }
            })
            .await
            .unwrap_err();
        assert!(error.contains("warmup RPC 2/3 failed: payload mismatch"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    struct Active(Arc<AtomicUsize>);

    impl Drop for Active {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn poisson_schedule_matches_reference_fixed_vector() {
        let mut rng = SeededRng::new(0x5eed_2026_0918);
        let expected = [
            258_292, 124_501, 131_192, 212_648, 346_233, 174_957, 324_031, 333_377, 117_648,
            247_724, 46_045, 213_350,
        ];
        for interval in expected {
            assert_eq!(rng.next_exponential_nanos(5_000.0), interval);
        }
    }

    #[test]
    fn test_seeded_rng_determinism() {
        let mut rng1 = SeededRng::new(42);
        let mut rng2 = SeededRng::new(42);

        for _ in 0..100 {
            assert_eq!(rng1.next_u64(), rng2.next_u64());
            assert_eq!(rng1.next_f64(), rng2.next_f64());
            assert_eq!(
                rng1.next_exponential_nanos(1000.0),
                rng2.next_exponential_nanos(1000.0)
            );
        }

        // Different seeds diverge
        let mut rng3 = SeededRng::new(99);
        assert_ne!(rng1.next_u64(), rng3.next_u64());
    }

    #[test]
    fn test_seeded_rng_mean_interval() {
        let mut rng = SeededRng::new(12345);
        let rate_qps = 1000.0;
        let samples = 20_000;
        let sum: u128 = (0..samples)
            .map(|_| rng.next_exponential_nanos(rate_qps) as u128)
            .sum();
        let mean = sum as f64 / samples as f64;
        let expected = 1_000_000_000.0 / rate_qps; // 1 ms = 1,000,000 ns
        let relative_error = (mean - expected).abs() / expected;

        // Mean should be within 3% of theoretical mean with 20,000 samples
        assert!(
            relative_error < 0.03,
            "mean {mean} differs from expected {expected} by {relative_error:.3}"
        );
    }

    #[test]
    fn test_dispatch_lag_is_measured_at_task_start() {
        let state = GeneratorState::new(true);
        let scheduled = Instant::now() - Duration::from_millis(10);
        let actual = state.record_scheduling_lag(scheduled, &());
        let samples = state.scheduling_lags.lock().unwrap().clone();
        assert_eq!(samples.len(), 1);
        assert!(samples[0] >= 10_000_000);
        assert!(actual >= scheduled + Duration::from_millis(10));
    }

    #[test]
    fn test_drain_waits_until_outcome_samples_are_committed() {
        let state = Arc::new(GeneratorState::new(true));
        state.active_in_flight.store(1, Ordering::SeqCst);
        let hold_samples = state.service_latencies.lock().unwrap();
        let worker_state = state.clone();
        let worker = std::thread::spawn(move || {
            let scheduled = Instant::now();
            worker_state.record_call_outcome(
                scheduled,
                scheduled,
                Err(RpcCallError::Status("RESOURCE_EXHAUSTED".into())),
                false,
                Some(Duration::from_millis(50)),
                (),
            );
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while state.completed_calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(state.completed_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.active_in_flight.load(Ordering::SeqCst),
            1,
            "drain must not return before latency and status samples are committed"
        );
        drop(hold_samples);
        worker.join().expect("call outcome worker");
        assert_eq!(state.active_in_flight.load(Ordering::SeqCst), 0);
        assert_eq!(state.e2e_latencies.lock().unwrap().len(), 1);
        assert_eq!(
            state
                .status_errors
                .lock()
                .unwrap()
                .get("RESOURCE_EXHAUSTED"),
            Some(&1)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn closed_loop_honors_configured_in_flight_limit() {
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let config = LoadConfig::closed(4, Duration::from_secs(2))
            .with_max_in_flight(1)
            .with_max_calls(32);
        let record = LoadGenerator::new(config)
            .run({
                let peak = peak.clone();
                move || {
                    let active = active.clone();
                    let peak = peak.clone();
                    async move {
                        let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                        let _guard = Active(active);
                        peak.fetch_max(count, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(1)).await;
                        Ok(())
                    }
                }
            })
            .await;
        record.require_success().expect("bounded load succeeds");
        assert_eq!(record.completed_calls, 32);
        assert_eq!(peak.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn closed_loop_count_is_exact_under_contention() {
        for limit in [0, 1, 7, 200] {
            for _ in 0..32 {
                let config = LoadConfig::closed(128, Duration::from_secs(2)).with_max_calls(limit);
                let record = LoadGenerator::new(config)
                    .run(|| async {
                        tokio::task::yield_now().await;
                        Ok(())
                    })
                    .await;
                assert_eq!(record.offered_calls, limit);
                assert_eq!(record.dispatched_calls, limit);
                assert_eq!(record.completed_calls, limit);
                assert_eq!(record.successful_calls, limit);
            }
        }
    }

    #[tokio::test]
    async fn test_closed_loop_concurrency() {
        let cfg = LoadConfig::closed(4, Duration::from_millis(100))
            .with_timeout(Duration::from_millis(50));
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(5)).await;
                Ok(())
            })
            .await;

        assert_eq!(record.distribution, LoadDistribution::Closed);
        assert!(record.offered_calls > 0);
        assert_eq!(record.offered_calls, record.dispatched_calls);
        assert_eq!(record.rejected_calls, 0);
        assert_eq!(record.unstarted_calls, 0);
        assert_eq!(record.successful_calls, record.completed_calls);
        assert_eq!(record.failed_calls, 0);
        record
            .require_success()
            .expect("all offered calls succeeded");

        // In closed-loop, scheduling lag is 0
        let lag_summary = record.scheduling_lag_summary().unwrap();
        assert_eq!(lag_summary.p50, 0);
        assert_eq!(lag_summary.max, 0);

        let metrics = record.to_rpc_metrics();
        assert_eq!(metrics.successful_rpcs, record.successful_calls);
        assert_eq!(metrics.offered_rpcs, Some(record.offered_calls));
        assert_eq!(metrics.queue_overflows, Some(0));
    }

    #[tokio::test]
    async fn completed_open_loop_tasks_are_reaped() {
        let mut tasks = JoinSet::new();
        for _ in 0..64 {
            tasks.spawn(async {});
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while !tasks.is_empty() {
                reap_finished_calls(&mut tasks);
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("completed tasks must not accumulate in a long run");
    }

    #[tokio::test]
    async fn scheduled_observer_sees_admitted_calls_even_if_cancelled_before_first_poll() {
        let admitted = Arc::new(AtomicUsize::new(0));
        let observed = admitted.clone();
        let generator = LoadGenerator::new(
            LoadConfig::open_constant(1e12, Duration::from_millis(10))
                .with_max_calls(1)
                .with_drain_timeout(Duration::ZERO),
        );
        let record = generator
            .run_scheduled_with_rejections(
                move |scheduled| {
                    assert!(scheduled <= Instant::now());
                    observed.fetch_add(1, Ordering::SeqCst);
                    std::future::pending::<Result<(), RpcCallError>>()
                },
                |_| {},
            )
            .await;
        assert_eq!(record.dispatched_calls, 1);
        assert_eq!(record.unfinished_calls, 1);
        assert_eq!(admitted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dropping_a_load_generator_cancels_its_active_calls() {
        let configs = [
            LoadConfig::closed(2, Duration::from_secs(30)),
            LoadConfig::open_constant(1_000.0, Duration::from_secs(30)).with_max_in_flight(2),
            LoadConfig::open_poisson(1_000.0, 42, Duration::from_secs(30)).with_max_in_flight(2),
        ];
        for config in configs {
            let distribution = config.distribution;
            let active = Arc::new(AtomicUsize::new(0));
            let observed = active.clone();
            let generator = LoadGenerator::new(config);
            let task = tokio::spawn(async move {
                generator
                    .run(move || {
                        let active = active.clone();
                        async move {
                            active.fetch_add(1, Ordering::SeqCst);
                            let _guard = Active(active);
                            std::future::pending::<()>().await;
                            Ok(())
                        }
                    })
                    .await
            });
            tokio::time::timeout(Duration::from_secs(2), async {
                while observed.load(Ordering::SeqCst) == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("load must dispatch a call before cancellation");
            task.abort();
            let _ = task.await;
            tokio::time::timeout(Duration::from_millis(500), async {
                while observed.load(Ordering::SeqCst) != 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{distribution:?} left detached calls running"));
        }
    }

    #[tokio::test]
    async fn unfinished_open_loop_calls_are_joined_before_reporting() {
        let active = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(AtomicUsize::new(0));
        let observed = active.clone();
        let started_calls = started.clone();
        let mut generator = LoadGenerator::new(
            LoadConfig::open_constant(1_000.0, Duration::from_millis(60))
                .with_max_in_flight(2)
                .with_drain_timeout(Duration::from_millis(10)),
        );
        generator.trace_offers = 2;
        let record = generator
            .run(move || {
                let active = active.clone();
                let started = started.clone();
                async move {
                    started.fetch_add(1, Ordering::SeqCst);
                    active.fetch_add(1, Ordering::SeqCst);
                    let _guard = Active(active);
                    std::future::pending::<()>().await;
                    Ok(())
                }
            })
            .await;
        assert!(started_calls.load(Ordering::SeqCst) > 0);
        let trace = record.offer_trace.as_ref().unwrap();
        assert!(
            trace
                .offers
                .iter()
                .any(|offer| offer.task_start_ns.is_some())
        );
        for offer in &trace.offers {
            assert_eq!(offer.outcome, offers::Outcome::Unfinished);
            assert!(offer.task_finish_ns.is_none());
        }
        assert_eq!(observed.load(Ordering::SeqCst), 0);
        assert_eq!(record.completed_calls, 0);
        assert_eq!(record.unfinished_calls, record.dispatched_calls);
        assert!(record.require_success().is_err());
        let metrics = record.to_rpc_metrics();
        assert_eq!(metrics.completed_rpcs, Some(0));
        assert_eq!(metrics.unfinished_rpcs, Some(record.dispatched_calls));
        assert_eq!(
            record.status_errors.get("UNFINISHED"),
            Some(&record.unfinished_calls)
        );
    }

    #[tokio::test]
    async fn delayed_open_loops_keep_the_last_scheduled_arrivals() {
        // The end is exclusive, including when a seeded arrival falls exactly on it.
        // These Poisson offsets are the cumulative reference vector above.
        let poisson =
            LoadConfig::open_poisson(5_000.0, 0x5eed_2026_0918, Duration::from_nanos(1_072_866));
        for (config, due) in [
            (
                LoadConfig::open_constant(1_000.0, Duration::from_millis(4)),
                vec![0, 1_000_000, 2_000_000, 3_000_000],
            ),
            (poisson.clone(), vec![258_292, 382_793, 513_985, 726_633]),
            (
                poisson.without_raw_samples().with_max_calls(2),
                vec![258_292, 382_793],
            ),
        ] {
            let collect = config.collect_samples;
            let (observed, samples) = std::sync::mpsc::sync_channel(due.len());
            let first = observed.clone();
            let record = LoadGenerator::new(config.with_max_in_flight(1))
                .run_scheduled_with_rejections(
                    move |scheduled| {
                        first.try_send(scheduled).unwrap();
                        // Hold the sole permit through the end of the window.
                        std::thread::sleep(Duration::from_millis(5));
                        async { Ok(()) }
                    },
                    |scheduled| observed.try_send(scheduled).unwrap(),
                )
                .await;
            let stamps: Vec<_> = samples.try_iter().collect();
            assert_eq!(stamps.len(), due.len());
            for (stamp, &offset) in stamps.iter().zip(&due) {
                assert_eq!(*stamp - stamps[0], Duration::from_nanos(offset - due[0]));
            }
            assert_eq!(record.offered_calls, due.len() as u64);
            assert_eq!(record.successful_calls, 1);
            assert_eq!(record.rejected_calls, record.offered_calls - 1);
            assert_eq!(record.unstarted_calls, record.rejected_calls);
            assert_eq!(
                record.status_errors["QUEUE_OVERFLOW"],
                record.rejected_calls
            );
            assert_eq!(
                record.scheduling_lags_nanos.len(),
                if collect { due.len() } else { 0 }
            );
        }
    }

    #[tokio::test]
    async fn exhausted_late_budget_marks_only_an_incomplete_schedule() {
        for count in [MAX_LATE_OFFERS, 2 * MAX_LATE_OFFERS] {
            let mut generator = LoadGenerator::new(
                LoadConfig::open_constant(1e9, Duration::from_nanos(count as u64))
                    .with_max_in_flight(1),
            );
            generator.trace_offers = 2;
            let record = generator
                .run(|| {
                    // By the second decision the entire schedule is overdue.
                    std::thread::sleep(Duration::from_millis(1));
                    async { Ok(()) }
                })
                .await;
            let offered = record.offered_calls;
            assert_eq!(
                record.to_rpc_metrics().first_unoffered_ns,
                record.first_unoffered_ns
            );
            let trace = record.offer_trace.as_ref().unwrap();
            assert_eq!(trace.omitted + 2, offered);
            assert_eq!(record.successful_calls, 1);
            assert_eq!(record.rejected_calls, offered - 1);
            assert_eq!(record.status_errors["QUEUE_OVERFLOW"], offered - 1);
            assert_eq!(record.scheduling_lags_nanos.len() as u64, offered);
            if count == MAX_LATE_OFFERS {
                assert_eq!(offered, count as u64);
                assert_eq!(record.first_unoffered_ns, None);
            } else {
                // Only the first call could have been on time. Each gap is 1 ns.
                assert!((MAX_LATE_OFFERS..=MAX_LATE_OFFERS + 1).contains(&(offered as usize)));
                assert_eq!(record.first_unoffered_ns, Some(offered));
                assert!(
                    record
                        .require_success()
                        .unwrap_err()
                        .contains("incomplete open-loop schedule")
                );
            }
        }
    }

    #[tokio::test]
    async fn delayed_generator_catches_up_before_the_first_task_can_start() {
        let generator = LoadGenerator::new(
            LoadConfig::open_constant(1_000.0, Duration::from_secs(5))
                .with_max_in_flight(1)
                .with_max_calls(8),
        );
        let mut trace = offers::Recorder::new(8, 1);
        let record = generator
            .run_open_loop(
                |_, _| async { Ok(()) },
                &|_| {},
                |start, due, gate| {
                    // Deliberately stall only the scheduler before the first
                    // admission. All eight offers are now due on this thread.
                    if due == 0 {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    trace.admit(start, due, gate)
                },
            )
            .await;
        let trace = trace.finish(record.offered_calls);
        assert_eq!((record.successful_calls, record.rejected_calls), (1, 7));
        assert_eq!(trace.omitted, 0);
        assert_eq!(trace.rejections.admitted_after_due.none_started, 7);
        let first = &trace.offers[0];
        assert_eq!(first.permits_before, 1);
        assert!(first.admitted && first.offered_ns >= 20_000_000);
        let started = first.task_start_ns.unwrap();
        let finished = first.task_finish_ns.unwrap();
        assert_eq!(first.outcome, offers::Outcome::Success);
        assert_eq!(record.service_latencies_nanos, [finished - started]);
        assert_eq!(record.e2e_latencies_nanos, [finished - first.scheduled_ns]);
        for (i, offer) in trace.offers.iter().enumerate() {
            assert_eq!(offer.scheduled_ns, i as u64 * 1_000_000);
            assert!(offer.offered_ns <= started);
            if i > 0 {
                assert_eq!(offer.permits_before, 0);
                assert!(!offer.admitted);
                assert_eq!(offer.task_start_ns, None);
            }
        }
    }

    #[test]
    fn trace_accounts_for_occupied_slots_beyond_the_prefix() {
        use offers::TaskObserver;

        let start = Instant::now();
        let gate = Arc::new(Semaphore::new(2));
        let mut trace = offers::Recorder::new(1, 2);
        let (a, first) = trace.admit(start, 0, &gate);
        let _a = a.unwrap();
        let (b, second) = trace.admit(start, 0, &gate);
        let b = b.unwrap();
        // Hold both permits through the next due time.
        let reject = |trace: &mut offers::Recorder| {
            // Use a distinct scheduled timestamp even on coarse clocks.
            let due = start.elapsed().as_nanos() as u64 + 1;
            assert!(trace.admit(start, due, &gate).0.is_err());
        };
        reject(&mut trace);
        second.started(Instant::now());
        reject(&mut trace);
        first.started(Instant::now());
        reject(&mut trace);
        drop(b);
        let (c, _) = trace.admit(start, start.elapsed().as_nanos() as u64, &gate);
        let _c = c.unwrap();
        reject(&mut trace);

        let trace = trace.finish(7);
        assert_eq!(trace.offers.len(), 1);
        assert_eq!(trace.omitted, 6);
        let full = trace.rejections.full_at_due;
        assert_eq!(full.none_started, 1);
        assert_eq!(full.some_started, 2);
        assert_eq!(full.all_started, 1);
    }

    #[tokio::test]
    async fn trace_distinguishes_unpolled_cancellation_from_rejection() {
        let mut generator = LoadGenerator::new(
            LoadConfig::open_constant(100.0, Duration::from_secs(5))
                .with_max_calls(1)
                .with_drain_timeout(Duration::ZERO),
        );
        generator.trace_offers = 1;
        let record = generator.run(std::future::pending).await;
        assert_eq!((record.unfinished_calls, record.failed_calls), (1, 1));
        assert_eq!((record.completed_calls, record.rejected_calls), (0, 0));
        let trace = record.offer_trace.unwrap();
        assert!(trace.offers[0].admitted);
        assert_eq!(trace.offers[0].task_start_ns, None);
        assert_eq!(trace.offers[0].task_finish_ns, None);
        assert_eq!(trace.offers[0].outcome, offers::Outcome::Unfinished);
    }

    #[tokio::test]
    async fn trace_joins_outcomes_by_offer_even_when_the_second_call_finishes_first() {
        use offers::Outcome;
        for collect in [true, false] {
            let mut cfg = LoadConfig::open_constant(1_000.0, Duration::from_secs(5))
                .with_max_calls(3)
                .with_max_in_flight(3);
            cfg.collect_samples = collect;
            let mut generator = LoadGenerator::new(cfg);
            generator.trace_offers = 3;
            let index = Arc::new(AtomicUsize::new(0));
            let ready = Arc::new(tokio::sync::Notify::new());
            let record = generator
                .run(move || {
                    let i = index.fetch_add(1, Ordering::Relaxed);
                    let ready = ready.clone();
                    async move {
                        match i {
                            0 => {
                                ready.notified().await;
                                Ok(())
                            }
                            1 => {
                                ready.notify_one();
                                Err(RpcCallError::Status("DEADLINE_EXCEEDED".into()))
                            }
                            _ => Err(RpcCallError::Timeout),
                        }
                    }
                })
                .await;
            let trace = record.offer_trace.unwrap();
            let offers = &trace.offers;
            assert_eq!(record.completed_calls, 3);
            assert_eq!((record.failed_calls, record.timed_out_calls), (2, 1));
            assert_eq!(
                offers.iter().map(|o| o.outcome).collect::<Vec<_>>(),
                [Outcome::Success, Outcome::Error, Outcome::Timeout]
            );
            assert!(offers[1].task_finish_ns.unwrap() <= offers[0].task_finish_ns.unwrap());
            let mut e2e = Vec::new();
            let mut service = Vec::new();
            for offer in offers {
                let start = offer.task_start_ns.unwrap();
                let finish = offer.task_finish_ns.unwrap();
                assert!(offer.offered_ns <= start && start <= finish);
                if collect {
                    e2e.push(finish - offer.scheduled_ns);
                    service.push(finish - start);
                }
            }
            for (mut samples, mut traced) in [
                (record.e2e_latencies_nanos, e2e),
                (record.service_latencies_nanos, service),
            ] {
                samples.sort_unstable();
                traced.sort_unstable();
                assert_eq!(samples, traced);
            }
        }
    }

    #[tokio::test]
    async fn trace_keeps_observed_timeout_separate_from_deadline_accounting() {
        let mut generator = LoadGenerator::new(
            LoadConfig::open_constant(100.0, Duration::from_secs(5))
                .with_max_calls(1)
                .with_timeout(Duration::ZERO),
        );
        generator.trace_offers = 1;
        // Keep the first poll busy past the zero deadline so an observation
        // copied from the clamped histogram would fail the strict comparison.
        let record = generator
            .run(|| async {
                std::thread::sleep(Duration::from_millis(2));
                std::future::pending().await
            })
            .await;
        assert_eq!((record.completed_calls, record.timed_out_calls), (1, 1));
        assert_eq!(record.service_latencies_nanos, [0]);
        let trace = record.offer_trace.unwrap();
        let offer = &trace.offers[0];
        assert_eq!(offer.outcome, offers::Outcome::Timeout);
        let started = offer.task_start_ns.unwrap();
        assert_eq!(record.e2e_latencies_nanos, [started - offer.scheduled_ns]);
        assert!(offer.task_finish_ns.unwrap() > started);
    }

    #[tokio::test]
    async fn fixed_count_duration_includes_the_last_completed_call() {
        let limit = Duration::from_secs(5);
        for config in [
            LoadConfig::open_constant(1_000.0, limit),
            LoadConfig::open_poisson(1_000.0, 42, limit),
            LoadConfig::closed(1, limit),
        ] {
            let record = LoadGenerator::new(config.with_max_calls(1))
                .run(|| async {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    Ok(())
                })
                .await;
            record.require_success().unwrap();
            assert_eq!(record.successful_calls, 1);
            let metrics = record.to_rpc_metrics();
            let latency = metrics.e2e_latency_nanos.unwrap().max_nanos;
            assert!(metrics.duration_nanos >= latency, "{record:?}");
        }
    }

    #[tokio::test]
    async fn test_open_loop_constant_arrival_schedule() {
        let cfg = LoadConfig::open_constant(200.0, Duration::from_millis(150))
            .with_timeout(Duration::from_millis(50))
            .with_max_calls(20);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(2)).await;
                Ok(())
            })
            .await;

        assert_eq!(record.distribution, LoadDistribution::Constant);
        assert!(record.offered_calls >= 15);
        assert_eq!(record.offered_calls, record.dispatched_calls);
        assert_eq!(record.rejected_calls, 0);
        assert_eq!(record.successful_calls, record.completed_calls);

        // Scheduling lag is recorded and non-negative
        let lag = record.scheduling_lag_summary().unwrap();
        assert!(lag.p50 <= lag.p99);
        assert!(lag.p99 <= lag.max);
    }

    #[tokio::test]
    async fn test_open_loop_poisson_arrival_schedule() {
        let seed = 0xbeef_cafe_1234;
        let cfg = LoadConfig::open_poisson(300.0, seed, Duration::from_millis(150))
            .with_timeout(Duration::from_millis(50))
            .with_max_calls(25);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(1)).await;
                Ok(())
            })
            .await;

        assert_eq!(record.distribution, LoadDistribution::Poisson);
        assert!(record.offered_calls >= 10);
        assert_eq!(record.offered_calls, record.dispatched_calls);
        assert_eq!(record.successful_calls, record.completed_calls);

        let lag = record.scheduling_lag_summary().unwrap();
        assert!(lag.p50 <= lag.p99);
        assert!(lag.p99 <= lag.max);

        // Verify repeatability with same seed
        let gen2 = LoadGenerator::new(
            LoadConfig::open_poisson(300.0, seed, Duration::from_millis(150))
                .with_timeout(Duration::from_millis(50))
                .with_max_calls(25),
        );
        let mut rng1 = SeededRng::new(seed);
        let mut rng2 = SeededRng::new(gen2.cfg.seed);
        for _ in 0..10 {
            assert_eq!(rng1.next_u64(), rng2.next_u64());
        }
    }

    #[tokio::test]
    async fn test_bounded_in_flight_queue_overflow() {
        // High rate with small in-flight cap and long service time to force queue overflow
        let cap = 3;
        let observed_rejections = Arc::new(AtomicUsize::new(0));
        let rejection_counter = observed_rejections.clone();
        let cfg = LoadConfig::open_constant(1000.0, Duration::from_millis(50))
            .with_max_in_flight(cap)
            .with_timeout(Duration::from_millis(200))
            .with_max_calls(30);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run_with_rejections(
                || async {
                    // Server stalls for 100 ms
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok(())
                },
                move || {
                    rejection_counter.fetch_add(1, Ordering::Relaxed);
                },
            )
            .await;

        // Queue overflow must have been recorded, bounding memory growth
        assert!(
            record.rejected_calls > 0,
            "expected queue overflow rejections, got 0"
        );
        assert_eq!(record.rejected_calls, record.unstarted_calls);
        assert_eq!(
            observed_rejections.load(Ordering::Relaxed) as u64,
            record.rejected_calls,
            "the worker must observe every rejected offered call"
        );
        assert_eq!(
            record.offered_calls,
            record.dispatched_calls + record.unstarted_calls
        );
        assert!(record.dispatched_calls <= cap as u64 + 10);
        assert!(record.status_errors.contains_key("QUEUE_OVERFLOW"));
        assert!(record.require_success().is_err());

        let metrics = record.to_rpc_metrics();
        assert_eq!(metrics.queue_overflows, Some(record.rejected_calls));
        assert_eq!(metrics.unstarted_rpcs, Some(record.unstarted_calls));
    }

    #[tokio::test]
    async fn worker_load_retains_counts_without_unbounded_raw_samples() {
        let r#gen = LoadGenerator::new(
            LoadConfig::closed(1, Duration::from_millis(100))
                .with_max_calls(3)
                .without_raw_samples(),
        );
        let record = r#gen.run(|| async { Ok(()) }).await;
        assert_eq!(record.offered_calls, 3);
        assert_eq!(record.dispatched_calls, 3);
        assert_eq!(record.successful_calls, 3);
        assert_eq!(record.completed_calls, 3);
        assert!(record.scheduling_lags_nanos.is_empty());
        assert!(record.service_latencies_nanos.is_empty());
        assert!(record.e2e_latencies_nanos.is_empty());
    }

    #[tokio::test]
    async fn caller_reported_timeout_preserves_counts_without_raw_samples() {
        let r#gen = LoadGenerator::new(
            LoadConfig::closed(1, Duration::from_millis(100))
                .with_max_calls(1)
                .without_timeout()
                .without_raw_samples(),
        );
        let record = r#gen.run(|| async { Err(RpcCallError::Timeout) }).await;
        assert_eq!(record.offered_calls, 1);
        assert_eq!(record.completed_calls, 1);
        assert_eq!(record.timed_out_calls, 1);
        assert_eq!(record.failed_calls, 1);
        assert_eq!(record.status_errors.get("DEADLINE_EXCEEDED"), Some(&1));
        assert!(record.service_latencies_nanos.is_empty());
    }

    #[tokio::test]
    async fn poisson_rejections_are_observed_without_raw_sample_retention() {
        let observed_rejections = Arc::new(AtomicUsize::new(0));
        let callback_count = observed_rejections.clone();
        let r#gen = LoadGenerator::new(
            LoadConfig::open_poisson(10_000.0, 42, Duration::from_millis(50))
                .with_max_in_flight(1)
                .with_max_calls(30)
                .without_raw_samples(),
        );
        let record = r#gen
            .run_with_rejections(
                || async {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok(())
                },
                move || {
                    callback_count.fetch_add(1, Ordering::Relaxed);
                },
            )
            .await;
        assert!(record.rejected_calls > 0);
        assert_eq!(
            observed_rejections.load(Ordering::Relaxed) as u64,
            record.rejected_calls
        );
        assert_eq!(
            record.offered_calls,
            record.dispatched_calls + record.rejected_calls
        );
        assert_eq!(
            record.status_errors.get("QUEUE_OVERFLOW"),
            Some(&record.rejected_calls)
        );
        assert!(record.scheduling_lags_nanos.is_empty());
        assert!(record.service_latencies_nanos.is_empty());
        assert!(record.e2e_latencies_nanos.is_empty());
    }

    #[tokio::test]
    async fn test_timeout_and_unstarted_calls_tracking() {
        // Service time is 60ms, but timeout is 10ms -> all calls must time out
        let cfg = LoadConfig::open_constant(100.0, Duration::from_millis(60))
            .with_timeout(Duration::from_millis(10))
            .with_max_calls(5);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(60)).await;
                Ok(())
            })
            .await;

        assert!(record.timed_out_calls > 0);
        assert!(record.require_success().is_err());
        assert_eq!(record.timed_out_calls, record.failed_calls);
        assert_eq!(record.successful_calls, 0);
        assert!(record.status_errors.contains_key("DEADLINE_EXCEEDED"));

        // Never drop timed-out calls from latency measurements:
        // Latency must be at least timeout (10 ms = 10,000,000 ns)
        assert_eq!(
            record.service_latencies_nanos.len(),
            record.completed_calls as usize
        );
        for &lat in &record.service_latencies_nanos {
            assert!(lat >= 10_000_000, "latency {lat} < timeout 10ms");
        }
    }

    #[tokio::test]
    async fn test_never_drop_failures() {
        // Calls fail with application error
        let cfg = LoadConfig::open_constant(200.0, Duration::from_millis(50))
            .with_timeout(Duration::from_millis(50))
            .with_max_calls(6);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(1)).await;
                Err(RpcCallError::Status("UNAVAILABLE".to_string()))
            })
            .await;

        assert_eq!(record.failed_calls, record.completed_calls);
        assert!(record.require_success().is_err());
        assert_eq!(record.successful_calls, 0);
        assert_eq!(
            record
                .status_errors
                .get("UNAVAILABLE")
                .copied()
                .unwrap_or(0),
            record.failed_calls
        );

        // Latencies must still be recorded for failed calls
        assert_eq!(
            record.e2e_latencies_nanos.len(),
            record.completed_calls as usize
        );
    }

    #[tokio::test]
    async fn test_coordination_omission_measurement() {
        // In open loop, scheduled arrival times advance independently of delays.
        // We simulate a stall of 20ms during a 500 QPS test (arrival every 2ms).
        // Scheduling lag will reflect the stall, and end-to-end latency will
        // capture the queued delay.
        let cfg = LoadConfig::open_constant(200.0, Duration::from_millis(60))
            .with_timeout(Duration::from_millis(100))
            .with_max_calls(6);
        let r#gen = LoadGenerator::new(cfg);

        let call_idx = Arc::new(AtomicUsize::new(0));
        let record = r#gen
            .run(move || {
                let idx = call_idx.fetch_add(1, Ordering::SeqCst);
                async move {
                    if idx == 0 {
                        // First call stalls for 25ms
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    } else {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    Ok(())
                }
            })
            .await;

        assert!(record.completed_calls >= 4);
        let e2e_dist = record.e2e_latency_distribution().unwrap();
        // The stalled call should have high e2e latency
        assert!(e2e_dist.max_nanos >= 20_000_000);
    }

    #[tokio::test]
    async fn test_to_rpc_metrics_validation() {
        let cfg = LoadConfig::open_constant(100.0, Duration::from_millis(50))
            .with_timeout(Duration::from_millis(50))
            .with_max_calls(4);
        let r#gen = LoadGenerator::new(cfg);

        let record = r#gen
            .run(|| async {
                tokio::time::sleep(Duration::from_millis(1)).await;
                Ok(())
            })
            .await;

        let metrics = record.to_rpc_metrics();
        assert_eq!(metrics.attempted_rpcs, record.dispatched_calls);
        assert_eq!(metrics.successful_rpcs, record.successful_calls);
        assert_eq!(metrics.failed_rpcs, record.failed_calls);
        assert_eq!(metrics.offered_rpcs, Some(record.offered_calls));
        assert_eq!(metrics.dispatched_rpcs, Some(record.dispatched_calls));
        assert_eq!(metrics.completed_rpcs, Some(record.completed_calls));
        assert_eq!(metrics.unstarted_rpcs, Some(record.unstarted_calls));
        assert_eq!(metrics.unfinished_rpcs, Some(record.unfinished_calls));
        assert!(metrics.scheduling_lag_nanos.is_some());
        record.require_success().expect("all four calls completed");

        let empty =
            LoadGenerator::new(LoadConfig::closed(1, Duration::from_millis(1)).with_max_calls(0))
                .run(|| async { Ok(()) })
                .await;
        assert_eq!(empty.offered_calls, 0);
        assert!(
            empty.require_success().is_err(),
            "no calls cannot qualify a run"
        );
    }
}
