//! Turns discovery responses into a routing table (A74).
//!
//! One task per channel owns the resource cache. After every change it walks
//! the graph from the listener down to the endpoints. The walk decides which
//! resources to subscribe to, and whatever it did not visit is dropped. A new
//! routing table is published only once every cluster in it has an answer, so
//! a route never points at a cluster that is still loading.

use super::ads::{Ads, Command, Event, Source};
use super::bootstrap::{Server, Target, XdsBootstrap, authority_of};
use super::lrs::{ClusterLoad, Loads, LocalityId, Lock, Reporter};
use super::resource::{
    self, Action, Cluster, Discovery, Kind, Listener, Locality, Resource, RouteConfig, RouteSource,
    VirtualHost,
};
use super::router::{ClusterView, Routes, Table, TableWatch};
use super::security::Security;
use crate::client::pool;
use crate::config::ChannelConfig;
use crate::resolver::{
    ConfigUpdate, Resolution, ResolvedAddress, ResolvedEndpoint, ResolverConfig, ResolverTask,
};
use crate::service_config::SharedServiceConfig;
use crate::status::{Code, Status};
use crate::tls::ClientTls;
use crate::{Channel, resolver};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

/// A server that has not mentioned a resource after this long does not have
/// it.
const RESOURCE_TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 15_000 });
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

#[derive(Default)]
struct Entry {
    value: Option<Resource>,
    /// Why there is no value, or what went wrong since it arrived.
    error: Option<Status>,
    deadline: Option<Instant>,
    /// The server that sent the value.
    source: Option<Source>,
}

enum Lookup {
    Pending,
    Found(Resource),
    Failed(Status),
}

/// Everything about one authority's servers.
struct Authority {
    servers: Arc<[Server]>,
    /// `streams[i]` talks to `servers[i]`. All but the last have failed and
    /// keep retrying, and the first one to recover closes the rest (A71).
    streams: Vec<Ads>,
    connected: bool,
    sent: HashMap<Kind, BTreeSet<String>>,
}

type Key = (Kind, String);

enum Input {
    Ads(Source, Event),
    Dns(String, Result<Vec<SocketAddr>, Status>),
    Expired,
}

pub(super) struct Driver {
    settings: Settings,
    listener: String,
    cache: BTreeMap<Key, Entry>,
    visited: BTreeSet<Key>,
    authorities: HashMap<Option<String>, Authority>,
    /// Load reports, by the server that receives them.
    reporters: HashMap<Source, Reporter>,
    dns: HashMap<String, Dns>,
    visited_dns: HashSet<String>,
    clusters: HashMap<String, ClusterState>,
    /// Clusters the published table can still send requests to.
    published: BTreeSet<String>,
    ads_events: Inbox<(Source, Event)>,
    dns_events: Inbox<DnsEvent>,
    table: watch::Sender<Option<Arc<Table>>>,
}

type Inbox<T> = (mpsc::Sender<T>, mpsc::Receiver<T>);

type DnsEvent = (String, Result<Vec<SocketAddr>, Status>);

struct Dns {
    addresses: Option<Result<Vec<SocketAddr>, Status>>,
    _task: ResolverTask,
}

/// A cluster the routes name, with the channel that carries its requests.
struct ClusterState {
    channel: Channel,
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
            settings,
            listener,
            cache: BTreeMap::new(),
            visited: BTreeSet::new(),
            authorities: HashMap::new(),
            reporters: HashMap::new(),
            dns: HashMap::new(),
            visited_dns: HashSet::new(),
            clusters: HashMap::new(),
            published: BTreeSet::new(),
            ads_events: mpsc::channel(4),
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
        let deadline = self.cache.values().filter_map(|entry| entry.deadline).min();
        let expired = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            Some((source, event)) = self.ads_events.1.recv() => Input::Ads(source, event),
            Some((host, result)) = self.dns_events.1.recv() => Input::Dns(host, result),
            () = expired => Input::Expired,
        }
    }

    fn apply(&mut self, input: Input) {
        match input {
            Input::Ads(source, event) => self.on_ads(&source, event),
            Input::Dns(host, result) => {
                if let Some(dns) = self.dns.get_mut(&host) {
                    // Keep the last good addresses through a failure.
                    if result.is_ok() || !matches!(dns.addresses, Some(Ok(_))) {
                        dns.addresses = Some(result);
                    }
                }
            }
            Input::Expired => {
                let now = Instant::now();
                for ((kind, name), entry) in &mut self.cache {
                    if entry.deadline.is_some_and(|at| at <= now) {
                        entry.deadline = None;
                        entry.error = Some(missing(*kind, name));
                    }
                }
            }
        }
    }

    // Discovery.

    fn on_ads(&mut self, source: &Source, event: Event) {
        let Some(authority) = self.authorities.get_mut(&source.authority) else {
            return;
        };
        if source.server >= authority.streams.len() {
            // A fallback stream that a better server has replaced.
            return;
        }
        let entries = self
            .cache
            .iter_mut()
            .filter(|((_, name), _)| authority_of(name) == source.authority.as_deref());
        match event {
            Event::Connected => {
                authority.connected = true;
                let deadline = Instant::now() + RESOURCE_TIMEOUT;
                for (_, entry) in entries {
                    if entry.value.is_none() {
                        entry.deadline = Some(deadline);
                    }
                }
            }
            Event::Lost { status, heard } => {
                let newest = source.server + 1 == authority.streams.len();
                if newest {
                    authority.connected = false;
                }
                let mut starved = false;
                let fallback = authority
                    .servers
                    .get(source.server + 1)
                    .filter(|_| newest && !heard);
                for (_, entry) in entries {
                    if newest {
                        entry.deadline = None;
                    }
                    if entry.value.is_none() && !heard {
                        starved = true;
                        if fallback.is_none() && newest {
                            entry.error = Some(Status::unavailable(format!(
                                "xDS server is unreachable: {}",
                                status.message()
                            )));
                        }
                    }
                }
                if let Some(server) = fallback.filter(|_| starved) {
                    let ads = Ads::start(
                        server.clone(),
                        self.settings.bootstrap.node().clone(),
                        Source {
                            authority: source.authority.clone(),
                            server: source.server + 1,
                        },
                        self.ads_events.0.clone(),
                    );
                    for (kind, names) in &authority.sent {
                        ads.send(Command::Subscribe {
                            kind: *kind,
                            names: names.clone(),
                        });
                    }
                    authority.streams.push(ads);
                }
            }
            Event::Response {
                kind,
                version,
                nonce,
                resources,
            } => {
                authority.streams.truncate(source.server + 1);
                authority.connected = true;
                let ignore_deletion = authority
                    .servers
                    .get(source.server)
                    .is_some_and(|server| server.ignore_deletion);
                let error = self.accept(kind, &resources, source, ignore_deletion);
                if let Some(ads) = self
                    .authorities
                    .get(&source.authority)
                    .and_then(|authority| authority.streams.get(source.server))
                {
                    ads.send(Command::Answer {
                        kind,
                        version,
                        nonce,
                        error,
                    });
                }
            }
        }
    }

    /// Store one response and return the NACK text, if any. Valid resources
    /// are used even when others in the response are not (A46).
    fn accept(
        &mut self,
        kind: Kind,
        resources: &[pbrs::wkt::Any],
        source: &Source,
        ignore_deletion: bool,
    ) -> Option<String> {
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        for any in resources {
            let (name, mut parsed) = resource::parse(kind, any);
            if let Ok(Resource::Cluster(cluster)) = &parsed {
                if let Some(security) = &cluster.security {
                    if let Err(error) = security.check(&self.settings.bootstrap) {
                        parsed = Err(error);
                    }
                }
            }
            let entry = name
                .as_ref()
                .and_then(|name| self.cache.get_mut(&(kind, name.clone())));
            match parsed {
                Ok(value) => {
                    if let Some(entry) = entry {
                        *entry = Entry {
                            value: Some(value),
                            source: Some(source.clone()),
                            ..Entry::default()
                        };
                    }
                }
                Err(error) => {
                    let label = name.as_deref().unwrap_or("unnamed resource");
                    let error = format!("{label}: {error}");
                    if let Some(entry) = entry {
                        entry.deadline = None;
                        entry.error = Some(Status::unavailable(format!(
                            "invalid xDS {}: {error}",
                            kind.label()
                        )));
                    }
                    errors.push(error);
                }
            }
            seen.extend(name);
        }
        if kind.absence_deletes() && !ignore_deletion {
            for ((entry_kind, name), entry) in &mut self.cache {
                if *entry_kind == kind
                    && entry.value.is_some()
                    && !seen.contains(name)
                    && authority_of(name) == source.authority.as_deref()
                {
                    entry.value = None;
                    entry.error = Some(missing(kind, name));
                }
            }
        }
        (!errors.is_empty()).then(|| errors.join("; "))
    }

    /// Read a resource and keep it subscribed.
    fn lookup(&mut self, kind: Kind, name: &str) -> Lookup {
        let key = (kind, name.to_owned());
        let Some(entry) = self.cache.get(&key) else {
            let authority = authority_of(name).map(str::to_owned);
            let connected = self
                .authorities
                .get(&authority)
                .is_some_and(|authority| authority.connected);
            let error = self.settings.bootstrap.servers_for(name).err();
            let entry = Entry {
                value: None,
                deadline: (connected && error.is_none()).then(|| Instant::now() + RESOURCE_TIMEOUT),
                error,
                source: None,
            };
            let lookup = entry.error.clone().map_or(Lookup::Pending, Lookup::Failed);
            self.cache.insert(key.clone(), entry);
            self.visited.insert(key);
            return lookup;
        };
        let lookup = match (&entry.value, &entry.error) {
            (Some(value), _) => Lookup::Found(value.clone()),
            (None, Some(error)) => Lookup::Failed(error.clone()),
            (None, None) => Lookup::Pending,
        };
        self.visited.insert(key);
        lookup
    }

    /// Drop what the walk did not visit and tell the servers what is left.
    fn update_subscriptions(&mut self) {
        let visited = std::mem::take(&mut self.visited);
        self.cache.retain(|key, _| visited.contains(key));
        let visited_dns = std::mem::take(&mut self.visited_dns);
        self.dns.retain(|host, _| visited_dns.contains(host));

        let mut wanted: HashMap<Option<String>, HashMap<Kind, BTreeSet<String>>> = HashMap::new();
        for (kind, name) in visited {
            wanted
                .entry(authority_of(&name).map(str::to_owned))
                .or_default()
                .entry(kind)
                .or_default()
                .insert(name);
        }
        self.authorities.retain(|name, _| wanted.contains_key(name));
        self.reporters.retain(|_, reporter| !reporter.is_idle());
        for (name, mut kinds) in wanted {
            let authority = match self.authorities.entry(name.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let probe = kinds.values().flatten().next().cloned().unwrap_or_default();
                    let Ok(servers) = self.settings.bootstrap.servers_for(&probe) else {
                        continue;
                    };
                    let Some(server) = servers.first().cloned() else {
                        continue;
                    };
                    let ads = Ads::start(
                        server,
                        self.settings.bootstrap.node().clone(),
                        Source {
                            authority: name,
                            server: 0,
                        },
                        self.ads_events.0.clone(),
                    );
                    entry.insert(Authority {
                        servers,
                        streams: vec![ads],
                        connected: false,
                        sent: HashMap::new(),
                    })
                }
            };
            for kind in Kind::ALL {
                let names = kinds.remove(&kind).unwrap_or_default();
                if authority
                    .sent
                    .get(&kind)
                    .map_or(names.is_empty(), |sent| *sent == names)
                {
                    continue;
                }
                for ads in &authority.streams {
                    ads.send(Command::Subscribe {
                        kind,
                        names: names.clone(),
                    });
                }
                authority.sent.insert(kind, names);
            }
        }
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
        let listener: Arc<Listener> = match self.lookup(Kind::Listener, &listener_name) {
            Lookup::Pending => return None,
            Lookup::Failed(status) => return Some(Err(status)),
            Lookup::Found(Resource::Listener(listener)) => listener,
            Lookup::Found(_) => return None,
        };
        let config: Arc<RouteConfig> = match &listener.routes {
            RouteSource::Inline(config) => Arc::clone(config),
            RouteSource::Named(name) => match self.lookup(Kind::Route, name) {
                Lookup::Pending => return None,
                Lookup::Failed(status) => return Some(Err(status)),
                Lookup::Found(Resource::Route(config)) => config,
                Lookup::Found(_) => return None,
            },
        };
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
                Action::Unsupported => None,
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
                Action::Unsupported => SharedServiceConfig::default(),
            })
            .collect();
        Some(Ok(Routes {
            listener,
            config,
            host,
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
        let (mut endpoints, config) = lay_out(&leaves, &mut names);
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
        let in_flight = requests_in_flight(name, single.map_or("", Leaf::service));
        let mut load = None;
        let mut counted = HashMap::new();
        for leaf in &leaves {
            let Some(cluster) = self.load_of(leaf) else {
                continue;
            };
            for locality in leaf.priorities.iter().flatten() {
                let endpoint = cluster.endpoint(&locality.id, &leaf.cluster.load_metrics);
                for (address, _) in &locality.endpoints {
                    // An address in two clusters counts for the first, which
                    // is also the one that gets its traffic.
                    counted
                        .entry(*address)
                        .or_insert_with(|| Arc::clone(&endpoint));
                }
            }
            load = single.map(|_| cluster);
        }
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
                    Ok(tls) => (Some(tls.observed_like(self.settings.tls.as_ref())), None),
                    Err(status) => (self.settings.tls.clone(), Some(status)),
                },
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
            let (channel, broken) = pool::connect_xds_cluster(
                name,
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
                error: broken.clone().or(error),
            });
            self.clusters.insert(
                name.to_owned(),
                ClusterState {
                    channel,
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
            error: state.broken.clone().or(error),
        });
        Some(Arc::clone(&state.view))
    }

    /// The counters for a cluster whose server asked for load reports.
    fn load_of(&mut self, leaf: &Leaf) -> Option<Arc<ClusterLoad>> {
        let source = leaf.source.as_ref().filter(|_| leaf.cluster.report_load)?;
        if !self.reporters.contains_key(source) {
            let servers = &self.authorities.get(&source.authority)?.servers;
            let server = servers.get(source.server)?.clone();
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
        let cluster = match self.lookup(Kind::Cluster, name) {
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
            source: self
                .cache
                .get(&(Kind::Cluster, name.to_owned()))
                .and_then(|entry| entry.source.clone()),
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
                match self.lookup(Kind::Endpoints, service.as_deref().unwrap_or(name)) {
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
                        endpoints: addresses.into_iter().map(|address| (address, 1)).collect(),
                    }]];
                    // The name stands for one endpoint, whatever the policy
                    // is, so its addresses are alternatives (A61).
                    leaf.cluster = Arc::new(Cluster {
                        discovery: Discovery::Dns(host.clone()),
                        lb_policy: json!([{"pick_first": {}}]),
                        by_locality: false,
                        outlier: None,
                        max_requests: cluster.max_requests,
                        security: cluster.security.clone(),
                        report_load: cluster.report_load,
                        load_metrics: cluster.load_metrics.clone(),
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

fn missing(kind: Kind, name: &str) -> Status {
    Status::new(
        Code::Unavailable,
        format!("xDS {} {name:?} does not exist", kind.label()),
    )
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

/// The endpoint list and service config for a cluster's channel.
fn lay_out(
    leaves: &[Leaf],
    names: &mut HashMap<String, ChildNames>,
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
                for (address, weight) in &locality.endpoints {
                    // A policy that does not split by locality sees one
                    // list, so each endpoint carries its locality's share.
                    let weight = if by_locality {
                        *weight
                    } else {
                        weight.saturating_mul(locality.weight)
                    };
                    let endpoint = ResolvedEndpoint::new(ResolvedAddress::Tcp(*address))
                        .with_weight(weight)
                        .in_group(child.as_str(), 1);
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
    let config = json!({"loadBalancingConfig": [{
        "priority_experimental": {"children": children, "priorities": order},
    }]});
    (endpoints, config)
}
