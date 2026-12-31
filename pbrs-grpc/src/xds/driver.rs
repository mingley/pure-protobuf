//! Turns discovery responses into a routing table (A74).
//!
//! One task per channel owns the resource cache. After every change it walks
//! the graph from the listener down to the endpoints. The walk decides which
//! resources to subscribe to, and whatever it did not visit is dropped. A new
//! routing table is published only once every cluster in it has an answer, so
//! a route never points at a cluster that is still loading.

use super::ads::Source;
use super::bootstrap::{Target, XdsBootstrap};
use super::cache::{Cache, Change, Lookup};
use super::lrs::{ClusterLoad, Loads, LocalityId, Lock, Reporter};
use super::resource::{
    self, Action, Cluster, Discovery, Endpoint, Health, Kind, Listener, Locality, Resource,
    RouteConfig, RouteSource, SessionHosts, VirtualHost,
};
use super::router::{ClusterView, Names, Routes, Table, TableWatch};
use super::security::Security;
use crate::client::pool;
use crate::config::ChannelConfig;
use crate::metrics::{Place, Scope};
use crate::resolver::{
    ConfigUpdate, Resolution, ResolvedAddress, ResolvedEndpoint, ResolverConfig, ResolverTask,
    SessionRole,
};
use crate::service_config::SharedServiceConfig;
use crate::status::Status;
use crate::tls::ClientTls;
use crate::{Channel, resolver};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Aggregate clusters may nest this deep (A37).
const MAX_DEPTH: usize = 16;

/// What every cluster channel inherits from the channel the user built.
#[derive(Clone)]
pub(super) struct Settings {
    pub(super) bootstrap: XdsBootstrap,
    pub(super) target: Target,
    pub(super) authority: http::uri::Authority,
    pub(super) config: ChannelConfig,
    pub(super) tls: Option<ClientTls>,
    pub(super) resolver: ResolverConfig,
}

enum Input {
    Cache(Change),
    Dns(String, Result<Vec<SocketAddr>, Status>),
}

pub(super) struct Driver {
    settings: Settings,
    listener: String,
    cache: Cache,
    /// Load reports, by the server that receives them.
    reporters: HashMap<Source, Reporter>,
    dns: HashMap<String, Dns>,
    visited_dns: HashSet<String>,
    clusters: HashMap<String, ClusterState>,
    /// Clusters the published table can still send requests to.
    published: BTreeSet<String>,
    /// Whether the listener has session filters. They need to know about
    /// endpoints that drain (A55).
    sessions: bool,
    dns_events: (mpsc::Sender<DnsEvent>, mpsc::Receiver<DnsEvent>),
    table: watch::Sender<Option<Arc<Table>>>,
}

type DnsEvent = (String, Result<Vec<SocketAddr>, Status>);

struct Dns {
    addresses: Option<Result<Vec<SocketAddr>, Status>>,
    _task: ResolverTask,
}

/// A cluster the routes name, with the channel that carries its requests.
struct ClusterState {
    channel: Channel,
    scope: Arc<Scope>,
    updates: watch::Sender<Arc<Resolution>>,
    generation: u64,
    names: HashMap<String, ChildNames>,
    loads: Arc<Loads>,
    /// TLS that the channel was built with. A change needs a new channel.
    security: Option<Arc<Security>>,
    /// Why the channel could not be built.
    broken: Option<Status>,
    view: Arc<ClusterView>,
}

/// One cluster that has endpoints of its own.
struct Leaf {
    name: String,
    cluster: Arc<Cluster>,
    source: Option<Source>,
    priorities: Vec<Vec<Locality>>,
    drops: Vec<(String, u32)>,
}

impl Leaf {
    /// The EDS service name, or empty when the cluster does not set one.
    fn service(&self) -> &str {
        match &self.cluster.discovery {
            Discovery::Endpoints(Some(service)) => service,
            _ => "",
        }
    }
}

/// The number of requests a cluster has in progress. Circuit breakers count
/// every channel in the process (A32).
fn requests_in_flight(cluster: &str, service: &str) -> Arc<AtomicU32> {
    type Counts = HashMap<(String, String), Weak<AtomicU32>>;
    static COUNTS: OnceLock<Lock<Counts>> = OnceLock::new();
    COUNTS.get_or_init(Lock::default).with(|counts| {
        let key = (cluster.to_owned(), service.to_owned());
        if let Some(count) = counts.get(&key).and_then(Weak::upgrade) {
            return count;
        }
        counts.retain(|_, count| count.strong_count() > 0);
        let count = Arc::default();
        counts.insert(key, Arc::downgrade(&count));
        count
    })
}

impl Driver {
    /// Start the task. The table is `None` until the first complete answer.
    pub(super) fn start(settings: Settings) -> Result<(TableWatch, ResolverTask), Status> {
        let listener = settings.bootstrap.listener_name(&settings.target)?;
        let (table, receiver) = watch::channel(None);
        let driver = Self {
            cache: Cache::new(settings.bootstrap.clone(), settings.target.to_string()),
            settings,
            listener,
            reporters: HashMap::new(),
            dns: HashMap::new(),
            visited_dns: HashSet::new(),
            clusters: HashMap::new(),
            published: BTreeSet::new(),
            sessions: false,
            dns_events: mpsc::channel(4),
            table,
        };
        Ok((receiver, ResolverTask::new(tokio::spawn(driver.run()))))
    }

    async fn run(mut self) {
        loop {
            self.refresh().await;
            let input = self.next_input().await;
            self.apply(input);
        }
    }

    async fn next_input(&mut self) -> Input {
        tokio::select! {
            change = self.cache.changed() => Input::Cache(change),
            Some((host, result)) = self.dns_events.1.recv() => Input::Dns(host, result),
        }
    }

    fn apply(&mut self, input: Input) {
        match input {
            Input::Cache(change) => self.cache.apply(change),
            Input::Dns(host, result) => {
                if let Some(dns) = self.dns.get_mut(&host) {
                    // Keep the last good addresses through a failure.
                    if result.is_ok() || !matches!(dns.addresses, Some(Ok(_))) {
                        dns.addresses = Some(result);
                    }
                }
            }
        }
    }

    /// Drop what the walk did not visit and tell the servers what is left.
    fn update_subscriptions(&mut self) {
        let visited_dns = std::mem::take(&mut self.visited_dns);
        self.dns.retain(|host, _| visited_dns.contains(host));
        self.cache.finish_walk();
        self.reporters.retain(|_, reporter| !reporter.is_idle());
    }

    // The walk.

    async fn refresh(&mut self) {
        // Clusters in use keep getting endpoints while a new table loads.
        for name in self.published.clone() {
            self.update_cluster(&name).await;
        }
        if let Some(result) = self.build_routes().await {
            self.published = match &result {
                Ok(routes) => routes.clusters.keys().cloned().collect(),
                Err(_) => BTreeSet::new(),
            };
            self.table.send_replace(Some(Arc::new(Table { result })));
            let published = &self.published;
            self.clusters.retain(|name, _| published.contains(name));
        }
        self.update_subscriptions();
    }

    /// `None` while something the table needs is still loading.
    async fn build_routes(&mut self) -> Option<Result<Routes, Status>> {
        let listener_name = self.listener.clone();
        let listener: Arc<Listener> = match self.cache.lookup(Kind::Listener, &listener_name) {
            Lookup::Pending => return None,
            Lookup::Failed(status) => return Some(Err(status)),
            Lookup::Found(Resource::Listener(listener)) => listener,
            Lookup::Found(_) => {
                return Some(Err(Status::unavailable(format!(
                    "xDS listener {listener_name:?} is for servers"
                ))));
            }
        };
        self.sessions = !listener.sessions.is_empty();
        let (config, source): (Arc<RouteConfig>, _) = match &listener.routes {
            RouteSource::Inline(config) => (
                Arc::clone(config),
                self.cache.source(Kind::Listener, &listener_name),
            ),
            RouteSource::Named(name) => match self.cache.lookup(Kind::Route, name) {
                Lookup::Pending => return None,
                Lookup::Failed(status) => return Some(Err(status)),
                Lookup::Found(Resource::Route(config)) => {
                    (config, self.cache.source(Kind::Route, name))
                }
                Lookup::Found(_) => return None,
            },
        };
        let trusted = source
            .and_then(|source| self.cache.server(&source))
            .is_some_and(|server| server.trusted);
        let authority = self.settings.target.authority();
        let Some(host) = best_host(&config.virtual_hosts, authority) else {
            return Some(Err(Status::unavailable(format!(
                "no xDS virtual host matches {authority:?}"
            ))));
        };
        let virtual_host = config.virtual_hosts.get(host)?;
        let names: BTreeSet<String> = virtual_host
            .routes
            .iter()
            .filter_map(|route| match &route.action {
                Action::Forward(forward) => Some(&forward.clusters),
                Action::Handle | Action::Unsupported => None,
            })
            .flatten()
            .map(|cluster| cluster.name.clone())
            .collect();
        let mut clusters = HashMap::new();
        let mut complete = true;
        for name in names {
            // Visit every cluster, so that they all load in parallel.
            match self.update_cluster(&name).await {
                Some(view) => {
                    clusters.insert(name, view);
                }
                None => complete = false,
            }
        }
        if !complete {
            return None;
        }
        let service_configs = virtual_host
            .routes
            .iter()
            .map(|route| match &route.action {
                Action::Forward(forward) => forward
                    .retry
                    .as_ref()
                    .and_then(|retry| retry.service_config())
                    .map_or_else(SharedServiceConfig::default, SharedServiceConfig::new),
                Action::Handle | Action::Unsupported => SharedServiceConfig::default(),
            })
            .collect();
        Some(Ok(Routes {
            listener,
            config,
            host,
            trusted,
            clusters,
            service_configs,
        }))
    }

    /// Feed one cluster's channel, creating it when the cluster first
    /// resolves. `None` while it has never resolved.
    async fn update_cluster(&mut self, name: &str) -> Option<Arc<ClusterView>> {
        let mut leaves = Vec::new();
        let mut path = Vec::new();
        let mut error = None;
        let pending = !self.collect(name, &mut path, &mut leaves, &mut error);
        if pending {
            // A known cluster keeps its endpoints until the news is complete.
            return self.clusters.get(name).map(|state| Arc::clone(&state.view));
        }
        let mut names = self
            .clusters
            .get_mut(name)
            .map(|state| std::mem::take(&mut state.names))
            .unwrap_or_default();
        names.retain(|leaf, _| leaves.iter().any(|current| current.name == *leaf));
        let (mut endpoints, config) = lay_out(&leaves, &mut names, self.sessions);
        let config = config.to_string();
        let mut security = leaves
            .first()
            .and_then(|leaf| leaf.cluster.security.clone());
        if leaves.iter().any(|leaf| leaf.cluster.security != security) {
            // One channel carries them all.
            security = None;
            endpoints.clear();
            error = Some(Status::unavailable(format!(
                "clusters under xDS aggregate {name:?} have different TLS settings"
            )));
        }
        if endpoints.is_empty() && error.is_none() {
            error = Some(Status::unavailable(format!(
                "xDS cluster {name:?} has no usable endpoints"
            )));
        }
        // Counting and dropping need to know which leaf a request goes to.
        // Only a plain cluster has that answer before the endpoint pick.
        let single = match leaves.as_slice() {
            [leaf] if leaf.name == name => Some(leaf),
            _ => None,
        };
        let limits = single.map_or((None, Vec::new()), |leaf| {
            (Some(leaf.cluster.max_requests), leaf.drops.clone())
        });
        let default_place = Arc::new(Place {
            backend_service: single.map_or("", |leaf| &leaf.name).into(),
            locality: "".into(),
        });
        let places = locate(&leaves);
        let in_flight = requests_in_flight(name, single.map_or("", Leaf::service));
        let mut load = None;
        let mut counted = HashMap::new();
        for leaf in &leaves {
            let Some(cluster) = self.load_of(leaf) else {
                continue;
            };
            for locality in leaf.priorities.iter().flatten() {
                let endpoint = cluster.endpoint(&locality.id, &leaf.cluster.load_metrics);
                for Endpoint { address, .. } in &locality.endpoints {
                    // An address in two clusters counts for the first, which
                    // is also the one that gets its traffic.
                    counted
                        .entry(*address)
                        .or_insert_with(|| Arc::clone(&endpoint));
                }
            }
            load = single.map(|_| cluster);
        }
        let mut hostnames = HashMap::new();
        for endpoint in leaves
            .iter()
            .flat_map(|leaf| leaf.priorities.iter().flatten())
            .flat_map(|locality| &locality.endpoints)
        {
            if let Some(name) = &endpoint.hostname {
                hostnames
                    .entry(endpoint.address)
                    .or_insert_with(|| name.clone());
            }
        }
        let hostnames = (!hostnames.is_empty()).then(|| {
            Arc::new(Names {
                by_address: hostnames,
                // The control plane's own TLS settings name whom to trust.
                // The application's cover one name only.
                verified: match (&security, &self.settings.tls) {
                    (None, Some(tls)) => Some(tls.name()),
                    _ => None,
                },
            })
        });
        let hashes = leaves
            .iter()
            .any(|leaf| resource::hashes_requests(&leaf.cluster.lb_policy));
        let error = error.filter(|_| endpoints.is_empty());

        if self
            .clusters
            .get(name)
            .is_none_or(|state| state.security != security)
        {
            let (tls, unusable) = match &security {
                None => (self.settings.tls.clone(), None),
                Some(security) => match security.client_tls(&self.settings.bootstrap) {
                    Ok(tls) => {
                        let tls = tls.observed_like(self.settings.tls.as_ref());
                        (Some(tls), None)
                    }
                    Err(status) => (self.settings.tls.clone(), Some(status)),
                },
            };
            // An aggregate serves several, and each has a name of its own.
            let tls = match single {
                Some(leaf) => tls.map(|tls| tls.for_backend_service(&leaf.name)),
                None => tls,
            };
            if unusable.is_some() {
                // Without its TLS the cluster must not be contacted at all.
                endpoints.clear();
            }
            let initial = Arc::new(
                Resolution::from_endpoints(endpoints.clone(), 0)
                    .with_config(ConfigUpdate::Document(config.clone())),
            );
            let (updates, receiver) = watch::channel(Arc::clone(&initial));
            let authority = self.settings.authority.clone();
            let scope = Scope::new(&self.settings.target.to_string(), tls.is_some());
            scope.locate(default_place, places);
            let (channel, broken) = pool::connect_xds_cluster(
                name,
                Arc::clone(&scope),
                authority,
                self.settings.config,
                tls,
                initial,
                receiver,
            )
            .await;
            let broken = unusable.or(broken);
            let loads = Arc::new(Loads::default());
            loads.replace(counted);
            let view = Arc::new(ClusterView {
                channel: channel.clone(),
                in_flight,
                max_requests: limits.0,
                drops: limits.1,
                load,
                loads: (!loads.is_empty()).then(|| Arc::clone(&loads)),
                hashes,
                hostnames,
                error: broken.clone().or(error),
            });
            self.clusters.insert(
                name.to_owned(),
                ClusterState {
                    channel,
                    scope,
                    updates,
                    generation: 0,
                    names,
                    loads,
                    security,
                    broken,
                    view: Arc::clone(&view),
                },
            );
            return Some(view);
        }
        let state = self.clusters.get_mut(name)?;
        state.scope.locate(default_place, places);
        state.names = names;
        if state.broken.is_some() {
            endpoints.clear();
        }
        let next = Resolution::from_endpoints(endpoints, state.generation + 1)
            .with_config(ConfigUpdate::Document(config));
        let changed = {
            let current = state.updates.borrow();
            !current.same_endpoints(&next) || current.service_config() != next.service_config()
        };
        if changed {
            state.generation += 1;
            state.updates.send_replace(Arc::new(next));
        }
        state.loads.replace(counted);
        state.view = Arc::new(ClusterView {
            channel: state.channel.clone(),
            in_flight,
            max_requests: limits.0,
            drops: limits.1,
            load,
            loads: (!state.loads.is_empty()).then(|| Arc::clone(&state.loads)),
            hashes,
            hostnames,
            error: state.broken.clone().or(error),
        });
        Some(Arc::clone(&state.view))
    }

    /// The counters for a cluster whose server asked for load reports.
    fn load_of(&mut self, leaf: &Leaf) -> Option<Arc<ClusterLoad>> {
        let source = leaf.source.as_ref().filter(|_| leaf.cluster.report_load)?;
        if !self.reporters.contains_key(source) {
            let server = self.cache.server(source)?;
            let node = self.settings.bootstrap.node().clone();
            self.reporters
                .insert(source.clone(), Reporter::start(server, node));
        }
        let reporter = self.reporters.get(source)?;
        Some(reporter.cluster(&leaf.name, leaf.service()))
    }

    /// Append the leaf clusters under `name`, in priority order. Returns
    /// false while any of them is still loading.
    fn collect(
        &mut self,
        name: &str,
        path: &mut Vec<String>,
        leaves: &mut Vec<Leaf>,
        error: &mut Option<Status>,
    ) -> bool {
        if path.len() >= MAX_DEPTH {
            *error = Some(Status::unavailable(format!(
                "aggregate clusters nest deeper than {MAX_DEPTH} levels at {name:?}"
            )));
            return true;
        }
        // A cluster that appears twice keeps its first position (A37). That
        // also ends a loop, whose clusters then have no endpoints.
        if path.iter().any(|parent| parent == name) || leaves.iter().any(|leaf| leaf.name == name) {
            return true;
        }
        let cluster = match self.cache.lookup(Kind::Cluster, name) {
            Lookup::Found(Resource::Cluster(cluster)) => cluster,
            Lookup::Failed(status) => {
                *error = Some(status);
                return true;
            }
            Lookup::Pending | Lookup::Found(_) => return false,
        };
        let mut leaf = Leaf {
            name: name.to_owned(),
            cluster: Arc::clone(&cluster),
            source: self.cache.source(Kind::Cluster, name),
            priorities: Vec::new(),
            drops: Vec::new(),
        };
        match &cluster.discovery {
            Discovery::Aggregate(children) => {
                path.push(name.to_owned());
                let mut complete = true;
                for child in children {
                    complete &= self.collect(child, path, leaves, error);
                }
                path.pop();
                return complete;
            }
            Discovery::Endpoints(service) => {
                match self
                    .cache
                    .lookup(Kind::Endpoints, service.as_deref().unwrap_or(name))
                {
                    Lookup::Found(Resource::Endpoints(endpoints)) => {
                        leaf.priorities.clone_from(&endpoints.priorities);
                        leaf.drops.clone_from(&endpoints.drops);
                    }
                    Lookup::Failed(status) => *error = Some(status),
                    Lookup::Pending | Lookup::Found(_) => return false,
                }
            }
            Discovery::Dns(host) => match self.resolve_dns(host) {
                None => return false,
                Some(Err(status)) => *error = Some(status),
                Some(Ok(addresses)) => {
                    leaf.priorities = vec![vec![Locality {
                        name: "dns".into(),
                        id: LocalityId::default(),
                        weight: 1,
                        endpoints: addresses
                            .into_iter()
                            .map(|address| Endpoint {
                                hostname: host.parse().ok(),
                                ..Endpoint::new(address)
                            })
                            .collect(),
                    }]];
                    // The name stands for one endpoint, whatever the policy
                    // is, so its addresses are alternatives (A61).
                    leaf.cluster = Arc::new(Cluster {
                        discovery: Discovery::Dns(host.clone()),
                        lb_policy: json!([{"pick_first": {}}]),
                        by_locality: false,
                        outlier: None,
                        max_connections: None,
                        max_requests: cluster.max_requests,
                        security: cluster.security.clone(),
                        report_load: cluster.report_load,
                        load_metrics: cluster.load_metrics.clone(),
                        session_hosts: cluster.session_hosts,
                    });
                }
            },
        }
        leaves.push(leaf);
        true
    }

    fn resolve_dns(&mut self, host: &str) -> Option<Result<Vec<SocketAddr>, Status>> {
        self.visited_dns.insert(host.to_owned());
        if let Some(dns) = self.dns.get(host) {
            return dns.addresses.clone();
        }
        let task = tokio::spawn(watch_dns(
            host.to_owned(),
            self.settings.resolver.clone(),
            self.dns_events.0.clone(),
        ));
        self.dns.insert(
            host.to_owned(),
            Dns {
                addresses: None,
                _task: ResolverTask::new(task),
            },
        );
        None
    }
}

async fn watch_dns(host: String, config: ResolverConfig, events: mpsc::Sender<DnsEvent>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let built = match resolver::parse_target_uri(&format!("dns:///{host}")) {
            Ok(target) => resolver::resolver_for(&target, &config).await,
            Err(status) => Err(status),
        };
        let status = match built {
            Ok(built) => {
                let mut handle = built.into_handle();
                loop {
                    let addresses = handle
                        .watch
                        .borrow_and_update()
                        .addresses()
                        .iter()
                        .filter_map(|address| match address {
                            ResolvedAddress::Tcp(address) => Some(*address),
                            _ => None,
                        })
                        .collect();
                    if events.send((host.clone(), Ok(addresses))).await.is_err() {
                        return;
                    }
                    if handle.watch.changed().await.is_err() {
                        // A static answer never changes.
                        return std::future::pending().await;
                    }
                }
            }
            Err(status) => status,
        };
        let error = Status::unavailable(format!("resolve {host}: {}", status.message()));
        if events.send((host.clone(), Err(error))).await.is_err() {
            return;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(120));
    }
}

/// Exact, then `*suffix`, then `prefix*`, then `*`. The longest wins within
/// each form (A27).
pub(super) fn best_host(hosts: &[VirtualHost], authority: &str) -> Option<usize> {
    let authority = authority.to_lowercase();
    let mut best: Option<((u8, usize), usize)> = None;
    for (index, host) in hosts.iter().enumerate() {
        for domain in &host.domains {
            let rank = if domain == "*" {
                (0, 0)
            } else if let Some(suffix) = domain.strip_prefix('*') {
                if authority.len() <= suffix.len() || !authority.ends_with(suffix) {
                    continue;
                }
                (2, domain.len())
            } else if let Some(prefix) = domain.strip_suffix('*') {
                if authority.len() <= prefix.len() || !authority.starts_with(prefix) {
                    continue;
                }
                (1, domain.len())
            } else if *domain == authority {
                (3, 0)
            } else {
                continue;
            };
            if best.is_none_or(|(current, _)| rank > current) {
                best = Some((rank, index));
            }
        }
    }
    best.map(|(_, index)| index)
}

/// Priority names that follow localities, so that a priority keeps its
/// connections when levels are inserted or removed around it (A56).
#[derive(Default)]
struct ChildNames {
    by_locality: HashMap<Arc<str>, String>,
    next: usize,
}

impl ChildNames {
    fn assign(&mut self, cluster: &str, priorities: &[Vec<Locality>]) -> Vec<String> {
        let mut used = HashSet::new();
        let mut assigned = HashMap::new();
        let mut names = Vec::with_capacity(priorities.len());
        for level in priorities {
            let known = level
                .iter()
                .filter_map(|locality| self.by_locality.get(&locality.name))
                .find(|name| !used.contains(*name))
                .cloned();
            let name = known.unwrap_or_else(|| {
                self.next += 1;
                format!("{cluster}#{}", self.next)
            });
            for locality in level {
                assigned.insert(Arc::clone(&locality.name), name.clone());
            }
            used.insert(name.clone());
            names.push(name);
        }
        self.by_locality = assigned;
        names
    }
}

/// What sessions may do with an endpoint. `None` for one that takes no
/// requests at all.
const fn session_role(sessions: bool, hosts: SessionHosts, health: Health) -> Option<SessionRole> {
    Some(match (sessions, health, hosts.allow(health)) {
        (true, Health::Draining, true) => SessionRole::Draining,
        (_, Health::Draining, _) => return None,
        (false, ..) => SessionRole::None,
        (true, _, true) => SessionRole::Open,
        (true, _, false) => SessionRole::Closed,
    })
}

/// Metric labels for each endpoint (A78, A89). An address in two clusters has
/// those of the first, as for load reports.
fn locate(leaves: &[Leaf]) -> HashMap<ResolvedAddress, Arc<Place>> {
    let mut places = HashMap::new();
    for leaf in leaves {
        let backend_service: Arc<str> = leaf.name.as_str().into();
        for locality in leaf.priorities.iter().flatten() {
            let place = Arc::new(Place {
                backend_service: Arc::clone(&backend_service),
                locality: locality.id.label().into(),
            });
            for endpoint in &locality.endpoints {
                for address in [endpoint.address].iter().chain(&endpoint.alternates) {
                    places
                        .entry(ResolvedAddress::Tcp(*address))
                        .or_insert_with(|| Arc::clone(&place));
                }
            }
        }
    }
    places
}

/// The endpoint list and service config for a cluster's channel.
fn lay_out(
    leaves: &[Leaf],
    names: &mut HashMap<String, ChildNames>,
    sessions: bool,
) -> (Vec<ResolvedEndpoint>, Value) {
    let mut endpoints = Vec::new();
    let mut children = serde_json::Map::new();
    let mut order = Vec::new();
    for leaf in leaves {
        let by_locality = leaf.cluster.by_locality;
        // Outlier detection is also what splits by locality. Without
        // settings it ejects nothing.
        let settings = leaf.cluster.outlier.clone();
        let policy = match settings.or_else(|| by_locality.then(|| json!({}))) {
            None => leaf.cluster.lb_policy.clone(),
            Some(mut settings) => {
                if let Value::Object(settings) = &mut settings {
                    settings.insert("childPolicy".to_owned(), leaf.cluster.lb_policy.clone());
                }
                json!([{"outlier_detection": settings}])
            }
        };
        let assigned = names
            .entry(leaf.name.clone())
            .or_default()
            .assign(&leaf.name, &leaf.priorities);
        for (level, child) in leaf.priorities.iter().zip(assigned) {
            for locality in level {
                for Endpoint {
                    address,
                    alternates,
                    weight,
                    health,
                    hash_key,
                    hostname: _,
                } in &locality.endpoints
                {
                    let hosts = leaf.cluster.session_hosts;
                    let Some(session) = session_role(sessions, hosts, *health) else {
                        continue;
                    };
                    // A policy that does not split by locality sees one
                    // list, so each endpoint carries its locality's share.
                    let weight = if by_locality {
                        *weight
                    } else {
                        weight.saturating_mul(locality.weight)
                    };
                    let mut endpoint = ResolvedEndpoint::new(ResolvedAddress::Tcp(*address))
                        .with_weight(weight)
                        .in_group(child.as_str(), 1);
                    let others = alternates.iter().copied().map(ResolvedAddress::Tcp);
                    endpoint.alternates = others.collect();
                    endpoint.hash_key.clone_from(hash_key);
                    endpoint.session = session;
                    endpoints.push(if by_locality {
                        endpoint.in_group(Arc::clone(&locality.name), locality.weight)
                    } else {
                        endpoint
                    });
                }
            }
            children.insert(child.clone(), json!({"config": policy}));
            order.push(child);
        }
    }
    if order.is_empty() {
        return (
            endpoints,
            json!({"loadBalancingConfig": [{"round_robin": {}}]}),
        );
    }
    let policy = json!([{
        "priority_experimental": {"children": children, "priorities": order},
    }]);
    let mut config = serde_json::Map::from_iter([("loadBalancingConfig".to_owned(), policy)]);
    // One channel serves every leaf, so no leaf's limit may be exceeded.
    let limits = leaves.iter().map(|leaf| leaf.cluster.max_connections);
    if let Some(limit) = limits.min().flatten() {
        let scaling = json!({"maxConnectionsPerSubchannel": limit});
        config.insert("connectionScaling".to_owned(), scaling);
    }
    (endpoints, config.into())
}
