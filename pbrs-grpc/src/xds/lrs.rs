//! Load reports to the control plane (A27, A64, A85).
//!
//! Calls count themselves in shared atomics. One task per server that wants
//! reports collects the counts at the interval the server chose. The two
//! sides only share counters, so a dead stream never affects a call.

use super::bootstrap::Server;
use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::config::endpoint::v3 as endpoint_pb;
use super::proto::envoy::service::load_stats::v3 as lrs_pb;
use crate::Request;
use crate::lb::SharedRng;
use crate::orca::OrcaLoadReport;
use crate::resolver::ResolverTask;
use crate::status::Status;
use endpoint_pb::cluster_stats::DroppedRequests;
use lrs_pb::{LoadReportingServiceClient, LoadStatsRequest, LoadStatsResponse};
use pbrs::wkt::Duration as ProtoDuration;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// Shorter intervals from the server are raised to this.
const MIN_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1_000 });
/// Backends name the metrics, so the names kept between two reports have a
/// limit. Values for further names are left out.
const MAX_METRICS: usize = 1_000;

#[allow(
    clippy::disallowed_types,
    reason = "short synchronous updates that never cross an await"
)]
#[derive(Debug, Default)]
pub(super) struct Lock<T>(std::sync::Mutex<T>);

impl<T> Lock<T> {
    pub(super) fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        work(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct LocalityId {
    pub(super) region: String,
    pub(super) zone: String,
    pub(super) sub_zone: String,
}

impl LocalityId {
    /// `grpc.lb.locality` (A78).
    pub(super) fn label(&self) -> String {
        let Self {
            region,
            zone,
            sub_zone,
        } = self;
        format!("{{region=\"{region}\", zone=\"{zone}\", sub_zone=\"{sub_zone}\"}}")
    }
}

/// Which backend metrics a cluster wants in its reports (A85).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MetricFilter {
    cpu: bool,
    memory: bool,
    application: bool,
    all_named: bool,
    named: BTreeSet<String>,
}

impl MetricFilter {
    /// Unknown names are skipped, so that later ones stay compatible.
    pub(super) fn new(names: impl IntoIterator<Item = String>) -> Self {
        let mut filter = Self::default();
        for name in names {
            match name.as_str() {
                "cpu_utilization" => filter.cpu = true,
                "mem_utilization" => filter.memory = true,
                "application_utilization" => filter.application = true,
                "named_metrics.*" => filter.all_named = true,
                other => {
                    if let Some(name) = other.strip_prefix("named_metrics.") {
                        filter.named.insert(name.to_owned());
                    }
                }
            }
        }
        filter
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How many calls reported a metric, and the sum of what they reported.
#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    calls: u64,
    total: f64,
}

#[derive(Debug, Default)]
struct Metrics {
    cpu: Sum,
    memory: Sum,
    application: Sum,
    named: BTreeMap<String, Sum>,
}

impl Sum {
    fn add(&mut self, value: f64) {
        if value.is_finite() {
            self.calls += 1;
            self.total += value;
        }
    }

    fn message(self) -> Option<endpoint_pb::UnnamedEndpointLoadMetricStats> {
        (self.calls > 0).then(|| {
            let mut out = endpoint_pb::UnnamedEndpointLoadMetricStats::new();
            out.set_num_requests_finished_with_metric(self.calls);
            out.set_total_metric_value(self.total);
            out
        })
    }
}

/// Counters for the calls one locality of a cluster receives.
#[derive(Debug, Default)]
struct LocalityLoad {
    issued: AtomicU64,
    active: AtomicU64,
    succeeded: AtomicU64,
    failed: AtomicU64,
    metrics: Lock<Metrics>,
}

impl LocalityLoad {
    /// Take what happened since the last report. Active calls stay counted.
    fn take(&self, id: &LocalityId) -> Option<endpoint_pb::UpstreamLocalityStats> {
        let succeeded = self.succeeded.swap(0, Ordering::AcqRel);
        let active = self.active.load(Ordering::Acquire);
        let failed = self.failed.swap(0, Ordering::AcqRel);
        let issued = self.issued.swap(0, Ordering::AcqRel);
        if succeeded == 0 && active == 0 && failed == 0 && issued == 0 {
            return None;
        }
        let metrics = self.metrics.with(std::mem::take);
        let mut locality = core_pb::Locality::new();
        locality.set_region(id.region.as_str());
        locality.set_zone(id.zone.as_str());
        locality.set_sub_zone(id.sub_zone.as_str());
        let mut out = endpoint_pb::UpstreamLocalityStats::new();
        out.set_locality(locality);
        out.set_total_successful_requests(succeeded);
        out.set_total_requests_in_progress(active);
        out.set_total_error_requests(failed);
        out.set_total_issued_requests(issued);
        if let Some(sum) = metrics.cpu.message() {
            out.set_cpu_utilization(sum);
        }
        if let Some(sum) = metrics.memory.message() {
            out.set_mem_utilization(sum);
        }
        if let Some(sum) = metrics.application.message() {
            out.set_application_utilization(sum);
        }
        for (name, sum) in metrics.named {
            let mut stats = endpoint_pb::EndpointLoadMetricStats::new();
            stats.set_metric_name(format!("named_metrics.{name}"));
            stats.set_num_requests_finished_with_metric(sum.calls);
            stats.set_total_metric_value(sum.total);
            out.load_metric_stats_mut().push(stats);
        }
        Some(out)
    }

    fn record(&self, filter: &MetricFilter, report: &OrcaLoadReport) {
        self.metrics.with(|metrics| {
            if filter.cpu {
                metrics.cpu.add(report.cpu_utilization());
            }
            if filter.memory {
                metrics.memory.add(report.mem_utilization());
            }
            if filter.application {
                metrics.application.add(report.application_utilization());
            }
            if !filter.all_named && filter.named.is_empty() {
                return;
            }
            for (name, value) in report.named_metrics().iter() {
                let name = name.to_cow_lossy();
                if !filter.all_named && !filter.named.contains(name.as_ref()) {
                    continue;
                }
                if let Some(sum) = metrics.named.get_mut(name.as_ref()) {
                    sum.add(value);
                } else if value.is_finite() && metrics.named.len() < MAX_METRICS {
                    metrics
                        .named
                        .entry(name.into_owned())
                        .or_default()
                        .add(value);
                }
            }
        });
    }
}

/// The counters a call to one endpoint updates.
#[derive(Debug)]
pub(super) struct EndpointLoad {
    locality: Arc<LocalityLoad>,
    filter: MetricFilter,
}

/// One call in progress. Dropping it unfinished counts as an error.
pub(crate) struct CallLoad {
    endpoint: Arc<EndpointLoad>,
    succeeded: bool,
}

impl CallLoad {
    fn start(endpoint: Arc<EndpointLoad>) -> Self {
        endpoint.locality.active.fetch_add(1, Ordering::AcqRel);
        endpoint.locality.issued.fetch_add(1, Ordering::AcqRel);
        Self {
            endpoint,
            succeeded: false,
        }
    }

    pub(crate) fn wants_metrics(&self) -> bool {
        !self.endpoint.filter.is_empty()
    }

    pub(crate) fn finish(mut self, succeeded: bool, report: Option<&OrcaLoadReport>) {
        self.succeeded = succeeded;
        if let Some(report) = report {
            self.endpoint.locality.record(&self.endpoint.filter, report);
        }
    }
}

impl Drop for CallLoad {
    fn drop(&mut self) {
        let locality = &self.endpoint.locality;
        let outcome = if self.succeeded {
            &locality.succeeded
        } else {
            &locality.failed
        };
        outcome.fetch_add(1, Ordering::AcqRel);
        locality.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Finds the counters for the endpoint a call was given. It follows endpoint
/// updates, so a call that waited for one is still counted.
#[derive(Debug, Default)]
pub(crate) struct Loads(watch::Sender<HashMap<SocketAddr, Arc<EndpointLoad>>>);

impl Loads {
    pub(super) fn replace(&self, endpoints: HashMap<SocketAddr, Arc<EndpointLoad>>) {
        self.0.send_replace(endpoints);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    pub(crate) fn start(&self, address: SocketAddr) -> Option<CallLoad> {
        let endpoint = self.0.borrow().get(&address).cloned()?;
        Some(CallLoad::start(endpoint))
    }
}

/// Everything to report about one cluster.
#[derive(Debug)]
pub(super) struct ClusterLoad {
    name: String,
    /// The EDS service name, or empty.
    service: String,
    state: Lock<ClusterState>,
}

#[derive(Debug)]
struct ClusterState {
    /// By category. The empty one holds circuit breaker drops.
    drops: BTreeMap<String, u64>,
    localities: HashMap<LocalityId, Arc<LocalityLoad>>,
    reported: Instant,
}

impl ClusterLoad {
    fn new(name: &str, service: &str) -> Self {
        Self {
            name: name.to_owned(),
            service: service.to_owned(),
            state: Lock(
                ClusterState {
                    drops: BTreeMap::new(),
                    localities: HashMap::new(),
                    reported: Instant::now(),
                }
                .into(),
            ),
        }
    }

    pub(super) fn endpoint(&self, id: &LocalityId, filter: &MetricFilter) -> Arc<EndpointLoad> {
        let locality = self
            .state
            .with(|state| Arc::clone(state.localities.entry(id.clone()).or_default()));
        Arc::new(EndpointLoad {
            locality,
            filter: filter.clone(),
        })
    }

    /// Count a request that never reached an endpoint. Drops without a
    /// category only count towards the total.
    pub(super) fn dropped(&self, category: &str) {
        self.state.with(|state| {
            if let Some(count) = state.drops.get_mut(category) {
                *count += 1;
            } else {
                state.drops.insert(category.to_owned(), 1);
            }
        });
    }

    fn take(&self) -> Option<endpoint_pb::ClusterStats> {
        self.state.with(|state| {
            let mut stats = endpoint_pb::ClusterStats::new();
            let mut total = 0u64;
            for (category, count) in std::mem::take(&mut state.drops) {
                total += count;
                if !category.is_empty() {
                    let mut dropped = DroppedRequests::new();
                    dropped.set_category(category);
                    dropped.set_dropped_count(count);
                    stats.dropped_requests_mut().push(dropped);
                }
            }
            let mut quiet = total == 0;
            // An unused locality leaves after its last report.
            state.localities.retain(|id, load| {
                let used = Arc::strong_count(load) > 1;
                if let Some(load) = load.take(id) {
                    quiet = false;
                    stats.upstream_locality_stats_mut().push(load);
                }
                used
            });
            let now = Instant::now();
            let elapsed = now.duration_since(state.reported);
            state.reported = now;
            if quiet {
                return None;
            }
            stats.set_cluster_name(self.name.as_str());
            stats.set_cluster_service_name(self.service.as_str());
            stats.set_total_dropped_requests(total);
            stats.set_load_report_interval(proto_duration(elapsed));
            Some(stats)
        })
    }

    /// Whether a call or the routing table can still add to the counts.
    fn used(self: &Arc<Self>) -> bool {
        Arc::strong_count(self) > 1
            || self.state.with(|state| {
                state
                    .localities
                    .values()
                    .any(|load| Arc::strong_count(load) > 1)
            })
    }
}

fn proto_duration(value: Duration) -> ProtoDuration {
    let mut out = ProtoDuration::new();
    out.set_seconds(i64::try_from(value.as_secs()).unwrap_or(i64::MAX));
    out.set_nanos(i32::try_from(value.subsec_nanos()).unwrap_or(0));
    out
}

type Clusters = Arc<Lock<Vec<Arc<ClusterLoad>>>>;

/// Reports to one server until dropped.
pub(super) struct Reporter {
    clusters: Clusters,
    _task: ResolverTask,
}

impl Reporter {
    pub(super) fn start(server: Server, mut node: core_pb::Node) -> Self {
        node.client_features_mut()
            .push("envoy.lrs.supports_send_all_clusters");
        let clusters = Clusters::default();
        let task = tokio::spawn(run(server, node, Arc::clone(&clusters)));
        Self {
            clusters,
            _task: ResolverTask::new(task),
        }
    }

    pub(super) fn cluster(&self, name: &str, service: &str) -> Arc<ClusterLoad> {
        self.clusters.with(|clusters| {
            if let Some(known) = clusters
                .iter()
                .find(|load| load.name == name && load.service == service)
            {
                return Arc::clone(known);
            }
            let load = Arc::new(ClusterLoad::new(name, service));
            clusters.push(Arc::clone(&load));
            load
        })
    }

    /// Every cluster is gone and its last counts were sent.
    pub(super) fn is_idle(&self) -> bool {
        self.clusters.with(|clusters| clusters.is_empty())
    }
}

async fn run(server: Server, node: core_pb::Node, clusters: Clusters) {
    let rng = SharedRng::seed();
    let mut backoff = super::ads::Backoff::default();
    loop {
        let mut heard = false;
        // A server that cannot take reports does not matter to the calls.
        session(&server, &node, &clusters, &mut heard).await.ok();
        clusters.with(|clusters| clusters.retain(ClusterLoad::used));
        if heard {
            backoff = super::ads::Backoff::default();
        }
        tokio::time::sleep(backoff.next(&rng)).await;
    }
}

async fn session(
    server: &Server,
    node: &core_pb::Node,
    clusters: &Clusters,
    heard: &mut bool,
) -> Result<(), Status> {
    let client = LoadReportingServiceClient::new(server.connect().await?);
    let (outbound, call) = client.stream_load_stats(Request::new(()));
    let mut first = LoadStatsRequest::new();
    first.set_node(node.clone());
    let (sent, response) = tokio::join!(outbound.send(first), call);
    let mut inbound = response?.into_inner();
    sent?;
    let closed = || Status::unavailable("the server closed the stream");
    let mut plan = Plan::new(&inbound.message().await?.ok_or_else(closed)?);
    *heard = true;
    let mut due = Instant::now() + plan.interval;
    loop {
        tokio::select! {
            message = inbound.message() => {
                plan = Plan::new(&message?.ok_or_else(closed)?);
                due = Instant::now() + plan.interval;
            }
            () = tokio::time::sleep_until(due) => {
                due = Instant::now() + plan.interval;
                outbound.send(plan.collect(clusters)).await?;
            }
        }
    }
}

/// What the server asked for.
struct Plan {
    /// `None` reports every cluster.
    names: Option<BTreeSet<String>>,
    interval: Duration,
}

impl Plan {
    fn new(response: &LoadStatsResponse) -> Self {
        let interval = response.load_reporting_interval();
        let interval = Duration::new(
            u64::try_from(interval.seconds()).unwrap_or(0),
            u32::try_from(interval.nanos())
                .unwrap_or(0)
                .min(999_999_999),
        );
        let names: BTreeSet<_> = response
            .clusters()
            .into_iter()
            .map(|name| name.to_cow_lossy().into_owned())
            .collect();
        Self {
            names: (!response.send_all_clusters() && !names.is_empty()).then_some(names),
            // A year keeps the arithmetic in range.
            interval: interval.clamp(MIN_INTERVAL, Duration::from_secs(31_536_000)),
        }
    }

    fn collect(&self, clusters: &Clusters) -> LoadStatsRequest {
        let mut request = LoadStatsRequest::new();
        clusters.with(|clusters| {
            clusters.retain(|load| {
                // Checked first, so nothing can be added after the last take.
                let used = load.used();
                let wanted = self
                    .names
                    .as_ref()
                    .is_none_or(|names| names.contains(&load.name));
                if let Some(stats) = wanted.then(|| load.take()).flatten() {
                    request.cluster_stats_mut().push(stats);
                }
                used
            });
        });
        request
    }
}
