//! The resources one consumer has asked its control planes for.
//!
//! The consumer walks its resources with [`Cache::lookup`] after every change
//! and then calls [`Cache::finish_walk`]. That keeps what the walk visited
//! subscribed and drops the rest.

use super::ads::{Ads, Command, Event, Source};
use super::bootstrap::{Server, XdsBootstrap, authority_of};
use super::metrics;
use super::proto::envoy::admin::v3::{ClientResourceStatus, UpdateFailureState};
use super::proto::envoy::service::status::v3::ClientConfig;
use super::proto::envoy::service::status::v3::client_config::GenericXdsConfig;
use super::resource::{self, Kind, Resource};
use super::status;
use crate::status::{Code, Status};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc;
use tokio::time::Instant;

/// A server that has not mentioned a resource after this long does not have
/// it.
const RESOURCE_TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 15_000 });
#[derive(Default)]
struct Entry {
    value: Option<Resource>,
    /// Why there is no value, or what went wrong since it arrived.
    error: Option<Status>,
    deadline: Option<Instant>,
    /// The server that sent the value.
    source: Option<Source>,
    /// The value as the server sent it, for the status service.
    received: Option<Received>,
    /// The server does not have the resource.
    absent: bool,
    /// The last update that was refused, if none was accepted since.
    refused: Option<Refused>,
}

struct Received {
    version: Arc<str>,
    at: SystemTime,
    config: pbrs::wkt::Any,
}

struct Refused {
    version: Arc<str>,
    at: SystemTime,
    reason: String,
}

impl Entry {
    /// The cache state that metrics report (A78).
    fn state(&self) -> &'static str {
        match (&self.refused, &self.value) {
            (Some(_), Some(_)) => "nacked_but_cached",
            (Some(_), None) => "nacked",
            (None, Some(_)) => "acked",
            (None, None) if self.absent => "does_not_exist",
            (None, None) => "requested",
        }
    }

    /// The server does not have it, or no longer.
    fn remove(&mut self, status: Status) {
        *self = Self {
            error: Some(status),
            absent: true,
            ..Self::default()
        };
    }
}

pub(super) enum Lookup {
    Pending,
    Found(Resource),
    Failed(Status),
}

/// Everything about one authority's servers.
struct Authority {
    servers: Arc<[Server]>,
    /// `streams[i]` talks to `servers[i]`. All but the last have failed and
    /// keep retrying, and the first one to recover closes the rest (A71).
    streams: Vec<Stream>,
    connected: bool,
    sent: HashMap<Kind, BTreeSet<String>>,
}

struct Stream {
    ads: Ads,
    /// False from a failure until the next response (A57).
    works: bool,
}

impl Stream {
    fn new(ads: Ads) -> Self {
        Self { ads, works: true }
    }
}

type Key = (Kind, String);
type News = (Source, Event);

/// News for [`Cache::apply`].
pub(super) enum Change {
    Ads(Source, Event),
    Expired,
}

pub(super) struct Cache {
    bootstrap: XdsBootstrap,
    entries: BTreeMap<Key, Entry>,
    visited: BTreeSet<Key>,
    authorities: HashMap<Option<String>, Authority>,
    events: (mpsc::Sender<News>, mpsc::Receiver<News>),
    /// Questions from the status service.
    questions: mpsc::Receiver<status::Question>,
    scope: String,
    metrics: metrics::Client,
}

impl Cache {
    /// `scope` tells the caches of a process apart in the status service.
    pub(super) fn new(bootstrap: XdsBootstrap, scope: String) -> Self {
        Self {
            questions: status::register(),
            metrics: metrics::Client::new(&scope),
            scope,
            bootstrap,
            entries: BTreeMap::new(),
            visited: BTreeSet::new(),
            authorities: HashMap::new(),
            events: mpsc::channel(4),
        }
    }

    /// Wait for news. Dropping the future loses nothing.
    pub(super) async fn changed(&mut self) -> Change {
        let deadline = self
            .entries
            .values()
            .filter_map(|entry| entry.deadline)
            .min();
        let expired = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        let mut expired = std::pin::pin!(expired);
        loop {
            tokio::select! {
                Some((source, event)) = self.events.1.recv() => return Change::Ads(source, event),
                () = &mut expired => return Change::Expired,
                Some(question) = self.questions.recv() => {
                    let config = self.describe(question.contents);
                    question.answer(config);
                }
            }
        }
    }

    /// What the status service says about this cache (A40).
    fn describe(&self, contents: bool) -> ClientConfig {
        let mut out = ClientConfig::new();
        out.set_node(self.bootstrap.node().clone());
        out.set_client_scope(self.scope.as_str());
        for ((kind, name), entry) in &self.entries {
            let mut item = GenericXdsConfig::new();
            item.set_type_url(kind.type_url());
            item.set_name(name.as_str());
            item.set_client_status(if entry.refused.is_some() {
                ClientResourceStatus::Nacked
            } else if entry.value.is_some() {
                ClientResourceStatus::Acked
            } else if entry.absent {
                ClientResourceStatus::DoesNotExist
            } else {
                ClientResourceStatus::Requested
            });
            if let Some(received) = &entry.received {
                item.set_version_info(&*received.version);
                item.set_last_updated(status::timestamp(received.at));
                if contents {
                    item.set_xds_config(received.config.clone());
                }
            }
            if let Some(refused) = &entry.refused {
                let mut failure = UpdateFailureState::new();
                failure.set_version_info(&*refused.version);
                failure.set_last_update_attempt(status::timestamp(refused.at));
                failure.set_details(refused.reason.as_str());
                item.set_error_state(failure);
            }
            out.generic_xds_configs_mut().push(item);
        }
        out
    }

    pub(super) fn apply(&mut self, change: Change) {
        match change {
            Change::Ads(source, event) => self.on_ads(&source, event),
            Change::Expired => {
                let now = Instant::now();
                for ((kind, name), entry) in &mut self.entries {
                    if entry.deadline.is_some_and(|at| at <= now) {
                        entry.remove(missing(*kind, name));
                    }
                }
            }
        }
    }

    /// The server that sent a cached resource.
    pub(super) fn source(&self, kind: Kind, name: &str) -> Option<Source> {
        let entry = self.entries.get(&(kind, name.to_owned()))?;
        entry.source.clone()
    }

    pub(super) fn server(&self, source: &Source) -> Option<Server> {
        let authority = self.authorities.get(&source.authority)?;
        authority.servers.get(source.server).cloned()
    }

    fn on_ads(&mut self, source: &Source, event: Event) {
        let Some(authority) = self.authorities.get_mut(&source.authority) else {
            return;
        };
        if source.server >= authority.streams.len() {
            // A fallback stream that a better server has replaced.
            return;
        }
        let entries = self
            .entries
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
                let failed = authority
                    .streams
                    .get_mut(source.server)
                    .is_some_and(|stream| !heard && std::mem::take(&mut stream.works));
                if let Some(server) = authority.servers.get(source.server).filter(|_| failed) {
                    self.metrics.failed(&server.uri);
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
                        self.bootstrap.node().clone(),
                        Source {
                            authority: source.authority.clone(),
                            server: source.server + 1,
                        },
                        self.events.0.clone(),
                    );
                    for (kind, names) in &authority.sent {
                        ads.send(Command::Subscribe {
                            kind: *kind,
                            names: names.clone(),
                        });
                    }
                    authority.streams.push(Stream::new(ads));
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
                if let Some(stream) = authority.streams.last_mut() {
                    stream.works = true;
                }
                let error = self.accept(kind, &version, &resources, source);
                if let Some(stream) = self
                    .authorities
                    .get(&source.authority)
                    .and_then(|authority| authority.streams.get(source.server))
                {
                    stream.ads.send(Command::Answer {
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
        version: &str,
        resources: &[pbrs::wkt::Any],
        source: &Source,
    ) -> Option<String> {
        let server = self.server(source);
        let strict = server.as_ref().is_some_and(|s| s.fail_on_data_errors);
        let ignore_deletion = !strict && server.as_ref().is_some_and(|s| s.ignore_deletion);
        let version: Arc<str> = version.into();
        let at = SystemTime::now();
        let mut errors = Vec::new();
        let mut valid = 0;
        let mut seen = HashSet::new();
        for any in resources {
            let (name, mut parsed) = resource::parse(kind, any);
            let usable = match &parsed {
                Ok(Resource::Cluster(cluster)) => cluster
                    .security
                    .as_ref()
                    .map_or(Ok(()), |security| security.check(&self.bootstrap)),
                Ok(Resource::Inbound(listener)) => listener
                    .chains
                    .iter()
                    .filter_map(|chain| chain.security.as_ref())
                    .try_for_each(|security| security.check(&self.bootstrap)),
                _ => Ok(()),
            };
            if let Err(error) = usable {
                parsed = Err(error);
            }
            let entry = name
                .as_ref()
                .and_then(|name| self.entries.get_mut(&(kind, name.clone())));
            match parsed {
                Ok(value) => {
                    valid += 1;
                    if let Some(entry) = entry {
                        *entry = Entry {
                            value: Some(value),
                            source: Some(source.clone()),
                            received: Some(Received {
                                version: Arc::clone(&version),
                                at,
                                config: any.clone(),
                            }),
                            ..Entry::default()
                        };
                    }
                }
                Err(error) => {
                    let label = name.as_deref().unwrap_or("unnamed resource");
                    let error = format!("{label}: {error}");
                    if let Some(entry) = entry {
                        if strict {
                            // Do not run on the version before this one (A88).
                            *entry = Entry::default();
                        }
                        entry.deadline = None;
                        entry.error = Some(Status::unavailable(format!(
                            "invalid xDS {}: {error}",
                            kind.label()
                        )));
                        entry.refused = Some(Refused {
                            version: Arc::clone(&version),
                            at,
                            reason: error.clone(),
                        });
                    }
                    errors.push(error);
                }
            }
            seen.extend(name);
        }
        if let Some(server) = server {
            let refused = errors.len() as u64;
            self.metrics.received(&server.uri, kind, valid, refused);
        }
        if kind.absence_deletes() && !ignore_deletion {
            for ((entry_kind, name), entry) in &mut self.entries {
                if *entry_kind == kind
                    && entry.value.is_some()
                    && !seen.contains(name)
                    && authority_of(name) == source.authority.as_deref()
                {
                    entry.remove(missing(kind, name));
                }
            }
        }
        (!errors.is_empty()).then(|| errors.join("; "))
    }

    /// Read a resource and keep it subscribed.
    pub(super) fn lookup(&mut self, kind: Kind, name: &str) -> Lookup {
        let key = (kind, name.to_owned());
        let Some(entry) = self.entries.get(&key) else {
            let authority = authority_of(name).map(str::to_owned);
            let connected = self
                .authorities
                .get(&authority)
                .is_some_and(|authority| authority.connected);
            let error = self.bootstrap.servers_for(name).err();
            let entry = Entry {
                deadline: (connected && error.is_none()).then(|| Instant::now() + RESOURCE_TIMEOUT),
                error,
                ..Entry::default()
            };
            let lookup = entry.error.clone().map_or(Lookup::Pending, Lookup::Failed);
            self.entries.insert(key.clone(), entry);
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
    pub(super) fn finish_walk(&mut self) {
        let visited = std::mem::take(&mut self.visited);
        self.entries.retain(|key, _| visited.contains(key));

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
        for (name, mut kinds) in wanted {
            let authority = match self.authorities.entry(name.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let probe = kinds.values().flatten().next().cloned().unwrap_or_default();
                    let Ok(servers) = self.bootstrap.servers_for(&probe) else {
                        continue;
                    };
                    let Some(server) = servers.first().cloned() else {
                        continue;
                    };
                    let ads = Ads::start(
                        server,
                        self.bootstrap.node().clone(),
                        Source {
                            authority: name,
                            server: 0,
                        },
                        self.events.0.clone(),
                    );
                    entry.insert(Authority {
                        servers,
                        streams: vec![Stream::new(ads)],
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
                for stream in &authority.streams {
                    stream.ads.send(Command::Subscribe {
                        kind,
                        names: names.clone(),
                    });
                }
                authority.sent.insert(kind, names);
            }
        }
        self.metrics.publish(|| self.measure());
    }

    fn measure(&self) -> metrics::State {
        let streams = self.authorities.values().flat_map(|authority| {
            let servers = authority.servers.iter().zip(&authority.streams);
            servers.map(|(server, stream)| (server.uri.clone(), stream.works))
        });
        let resources = self.entries.iter().map(|((kind, name), entry)| {
            let authority = authority_of(name).map(str::to_owned);
            (authority, entry.state(), *kind)
        });
        metrics::State {
            servers: streams.collect(),
            resources: resources.collect(),
        }
    }
}

fn missing(kind: Kind, name: &str) -> Status {
    Status::new(
        Code::Unavailable,
        format!("xDS {} {name:?} does not exist", kind.label()),
    )
}
