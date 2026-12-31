//! Per-request routing (A28, A31, A32, A33, A42).

use super::bootstrap::{Target, XdsBootstrap};
use super::driver::{Driver, Settings};
use super::lrs::{CallLoad, ClusterLoad, Loads};
use super::resource::{
    Action, Fault, Filter, HashSource, HeaderMatcher, HeaderValueMatcher, Listener, PathMatcher,
    Route, RouteConfig, VirtualHost, WeightedCluster, code_from_http,
};
use super::session::{Affinity, Tag};
use crate::client::channel::ChannelLocal;
use crate::config::ChannelConfig;
use crate::interceptor::ResponseHook;
use crate::lb::SharedRng;
use crate::lb::xxh64;
use crate::metadata::Metadata;
use crate::request::{Call, Request};
use crate::resolver::{ResolvedAddress, ResolverConfig, ResolverTask};
use crate::service_config::SharedServiceConfig;
use crate::status::{Code, Status};
use crate::tls::ClientTls;
use crate::{Channel, Outgoing};
use http::uri::Authority;
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::watch;

/// What an `xds:` channel does with a request before it has an endpoint.
pub(crate) struct Router {
    table: TableWatch,
    /// Same for every request, and different between channels (A42).
    channel_hash: u64,
    rng: SharedRng,
    _driver: ResolverTask,
}

/// `None` until the first complete answer.
pub(super) type TableWatch = watch::Receiver<Option<Arc<Table>>>;

pub(super) struct Table {
    pub(super) result: Result<Routes, Status>,
}

pub(super) struct Routes {
    pub(super) listener: Arc<Listener>,
    pub(super) config: Arc<RouteConfig>,
    /// Index of the virtual host for this channel.
    pub(super) host: usize,
    /// Whether the server may choose the authority of a request (A81).
    pub(super) trusted: bool,
    pub(super) clusters: HashMap<String, Arc<ClusterView>>,
    /// Retry settings, by route index.
    pub(super) service_configs: Vec<SharedServiceConfig>,
}

/// The state of a cluster when the table was published.
pub(super) struct ClusterView {
    pub(super) channel: Channel,
    pub(super) in_flight: Arc<AtomicU32>,
    /// `None` when the limit cannot apply before the endpoint pick.
    pub(super) max_requests: Option<u32>,
    pub(super) drops: Vec<(String, u32)>,
    /// Counts what is dropped here, if the cluster reports its load.
    pub(super) load: Option<Arc<ClusterLoad>>,
    /// Counts what each endpoint receives.
    pub(super) loads: Option<Arc<Loads>>,
    pub(super) hashes: bool,
    pub(super) hostnames: Option<Arc<Names>>,
    /// Why the cluster has no endpoints.
    pub(super) error: Option<Status>,
}

/// Marks a channel whose request already has a route.
#[derive(Clone)]
pub(crate) struct Routed {
    limit: Option<Limit>,
    pub(crate) hash: Option<u64>,
    loads: Option<Arc<Loads>>,
    pub(crate) session: Option<Arc<Affinity>>,
    /// Set if each endpoint gets its own name as the authority.
    hostnames: Option<Arc<Names>>,
}

/// The hostnames of a cluster's endpoints (A81).
pub(super) struct Names {
    pub(super) by_address: HashMap<SocketAddr, Authority>,
    /// The one name that TLS checks, if the application chose it.
    pub(super) verified: Option<String>,
}

#[derive(Clone)]
struct Limit {
    in_flight: Arc<AtomicU32>,
    max: u32,
    load: Option<Arc<ClusterLoad>>,
}

/// Counts one request until it ends.
pub(crate) struct InFlight(Arc<AtomicU32>);

impl InFlight {
    fn enter(count: &Arc<AtomicU32>, max: u32) -> Option<Self> {
        let entered = Self(Arc::clone(count));
        // Dropping `entered` takes a rejected request back out.
        (count.fetch_add(1, Ordering::AcqRel) < max).then_some(entered)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Routed {
    /// Count the request against the cluster's circuit breaker (A32).
    pub(crate) fn admit(&self) -> Result<Option<InFlight>, Status> {
        let Some(limit) = &self.limit else {
            return Ok(None);
        };
        let entered = InFlight::enter(&limit.in_flight, limit.max);
        if entered.is_none() {
            if let Some(load) = &limit.load {
                load.dropped("");
            }
        }
        entered
            .map(Some)
            .ok_or_else(|| Status::unavailable("xDS cluster has too many concurrent requests"))
    }

    /// The authority for a request to `address`, if it is not the channel's.
    pub(crate) fn authority(&self, address: &ResolvedAddress) -> Result<Option<Authority>, Status> {
        let (Some(names), ResolvedAddress::Tcp(address)) = (&self.hostnames, address) else {
            return Ok(None);
        };
        let Some(name) = names.by_address.get(address) else {
            return Ok(None);
        };
        // The certificate proves the application's name and no other.
        if names
            .verified
            .as_ref()
            .is_some_and(|own| !own.eq_ignore_ascii_case(name.host().trim_matches(['[', ']'])))
        {
            return Err(Status::unavailable(format!(
                "xDS asks for authority {name}, which the channel's TLS settings do not verify"
            )));
        }
        Ok(Some(name.clone()))
    }

    /// Count an attempt that goes to `address`, for load reports.
    pub(crate) fn count(&self, address: &ResolvedAddress) -> Option<CallLoad> {
        match (&self.loads, address) {
            (Some(loads), ResolvedAddress::Tcp(address)) => loads.start(*address),
            _ => None,
        }
    }
}

/// Where a request goes, and what happens to it first.
pub(crate) struct Decision {
    pub(crate) channel: Channel,
    pause: Option<(Duration, Option<InFlight>)>,
    session: Option<Arc<Affinity>>,
}

impl Decision {
    /// Apply an injected delay to the call that `channel` started, and tell
    /// a caller whose call fails which backend its session has.
    pub(crate) fn finish<T: 'static>(self, call: Call<T>) -> Call<T> {
        let call = match self.session {
            Some(session) => call.on_error(move |status| {
                if status.is_peer_error() {
                    session.tag(status.metadata_mut());
                }
            }),
            None => call,
        };
        match self.pause {
            Some((delay, active)) => call.delayed(delay, active),
            None => call,
        }
    }
}

/// What the routes say about one request.
pub(crate) struct Plan {
    /// Where it goes, or why it fails.
    pub(crate) channel: Result<Channel, Status>,
    /// The time it has once `pause` is over.
    pub(crate) timeout: Option<Duration>,
    /// An injected delay, which comes before either outcome. The fault is
    /// active until it ends.
    pub(crate) pause: Option<(Duration, Option<InFlight>)>,
}

impl Channel {
    /// The session of the RPC this channel was made for.
    pub(crate) fn session(&self) -> Option<&Arc<Affinity>> {
        self.local.xds.as_ref()?.session.as_ref()
    }
}

impl Plan {
    fn failed(status: Status) -> Self {
        Self {
            channel: Err(status),
            timeout: None,
            pause: None,
        }
    }
}

struct Pick<'a> {
    view: &'a ClusterView,
    service_config: SharedServiceConfig,
    timeout: Option<Duration>,
    hash: Option<u64>,
    fault: FaultPlan,
    session: Option<Arc<Affinity>>,
    hostnames: Option<Arc<Names>>,
}

#[derive(Default)]
struct FaultPlan {
    delay: Option<(Duration, Option<InFlight>)>,
    abort: Option<Status>,
}

impl Router {
    /// Contact the control plane and wait for its first verdict. Failing to
    /// get a usable configuration does not fail this call: requests fail
    /// with the reason, and recover when the control plane does.
    pub(crate) async fn start(
        target: Target,
        authority: http::uri::Authority,
        config: ChannelConfig,
        tls: Option<ClientTls>,
        resolver: ResolverConfig,
    ) -> Result<Arc<Self>, Status> {
        let bootstrap = match resolver.xds_bootstrap() {
            Some(bootstrap) => bootstrap.clone(),
            None => XdsBootstrap::from_env().await?,
        };
        let (mut table, driver) = Driver::start(Settings {
            bootstrap,
            target,
            authority,
            config,
            tls,
            resolver,
        })?;
        table
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Status::internal("the xDS task stopped"))?;
        let rng = SharedRng::seed();
        Ok(Arc::new(Self {
            table,
            channel_hash: rng.below(u64::MAX),
            rng,
            _driver: driver,
        }))
    }

    pub(crate) fn connected(&self) -> bool {
        self.table.borrow().as_ref().is_some_and(|table| {
            table
                .result
                .as_ref()
                .is_ok_and(|routes| routes.clusters.values().any(|c| c.channel.connected()))
        })
    }

    /// Route one request whose defaults and interceptors have already run.
    pub(crate) fn route<T>(
        &self,
        root: &Channel,
        path: &str,
        request: &mut Request<T>,
        prepared: Result<(), Status>,
    ) -> Decision {
        let plan = match prepared {
            Ok(()) => self.plan(
                root,
                path,
                request.metadata(),
                request.timeout(),
                request.wait_for_ready(),
            ),
            Err(status) => Plan::failed(status),
        };
        if let Some(timeout) = plan.timeout {
            request.set_timeout(timeout);
        }
        let mut session = None;
        let channel = match plan.channel {
            Ok(mut channel) => {
                session = channel.session().cloned();
                if let Some(session) = &session {
                    let tag = Arc::new(Tag(Arc::clone(session))) as ResponseHook;
                    let local = Arc::make_mut(&mut channel.local);
                    local.response_interceptors = std::iter::once(tag)
                        .chain(local.response_interceptors.iter().cloned())
                        .collect();
                }
                channel
            }
            Err(status) => failing(root, status),
        };
        Decision {
            channel,
            pause: plan.pause,
            session,
        }
    }

    /// Decide where a request goes. `timeout` is the request's own.
    pub(crate) fn plan(
        &self,
        root: &Channel,
        path: &str,
        metadata: &Metadata,
        timeout: Option<Duration>,
        wait_for_ready: bool,
    ) -> Plan {
        let table = self.table.borrow().clone();
        let routes = table
            .as_ref()
            .ok_or_else(|| Status::unavailable("no xDS configuration"))
            .and_then(|table| table.result.as_ref().map_err(Clone::clone));
        let pick = match routes.and_then(|routes| self.pick(routes, path, metadata, wait_for_ready))
        {
            Ok(pick) => pick,
            Err(status) => return Plan::failed(status),
        };
        let mut timeout = match (timeout, pick.timeout) {
            (Some(own), Some(route)) => Some(own.min(route)),
            (own, route) => own.or(route),
        };
        let mut failure = pick.fault.abort;
        let mut pause = pick.fault.delay;
        if let (Some((delay, _)), Some(limit)) = (&mut pause, &mut timeout) {
            // The delay is part of the call's time.
            if *delay >= *limit {
                *delay = *limit;
                failure = Some(Status::deadline_exceeded());
            } else {
                *limit = limit.saturating_sub(*delay);
            }
        }
        let channel = match failure {
            Some(status) => Err(status),
            None => {
                let mut local = ChannelLocal::clone(&root.local);
                local.interceptors = Arc::from([]);
                local.service_config = pick.service_config;
                // The cluster decides whether its connections use TLS.
                local.https = pick.view.channel.local.https;
                local.xds = Some(Routed {
                    limit: pick.view.max_requests.map(|max| Limit {
                        in_flight: Arc::clone(&pick.view.in_flight),
                        max,
                        load: pick.view.load.clone(),
                    }),
                    hash: pick.hash,
                    loads: pick.view.loads.clone(),
                    session: pick.session,
                    hostnames: pick.hostnames,
                });
                Ok(Channel {
                    inner: Arc::clone(&pick.view.channel.inner),
                    local: Arc::new(local),
                })
            }
        };
        Plan {
            channel,
            timeout,
            pause,
        }
    }

    fn pick<'a>(
        &self,
        routes: &'a Routes,
        path: &str,
        metadata: &Metadata,
        wait_for_ready: bool,
    ) -> Result<Pick<'a>, Status> {
        let host = routes
            .config
            .virtual_hosts
            .get(routes.host)
            .ok_or_else(|| Status::internal("xDS virtual host is out of range"))?;
        let (index, route) = host
            .routes
            .iter()
            .enumerate()
            .find(|(_, route)| self.matches(route, path, metadata))
            .ok_or_else(|| Status::unavailable(format!("no xDS route matches {path}")))?;
        let Action::Forward(forward) = &route.action else {
            return Err(Status::unavailable(format!(
                "the xDS route for {path} does not forward requests"
            )));
        };
        let total: u64 = forward.clusters.iter().map(|c| u64::from(c.weight)).sum();
        let mut at = self.rng.below(total);
        let cluster = forward
            .clusters
            .iter()
            .find(|cluster| {
                let weight = u64::from(cluster.weight);
                let hit = at < weight;
                at = at.saturating_sub(weight);
                hit
            })
            .ok_or_else(|| Status::internal("xDS route has no cluster"))?;
        let fault = self.faults(&routes.listener, host, route, cluster, metadata);
        let session = session(&routes.listener, host, route, cluster, path, metadata);
        // A session stays in its cluster while the route still leads there
        // (A60).
        let name = session
            .as_ref()
            .and_then(|session| {
                let mut names = forward.clusters.iter().map(|cluster| &cluster.name);
                names.find(|name| *name == session.wanted_cluster())
            })
            .unwrap_or(&cluster.name);
        let view = routes
            .clusters
            .get(name)
            .ok_or_else(|| Status::internal("xDS cluster is not loaded"))?;
        if fault.abort.is_none() {
            if let Some(status) = view.error.as_ref().filter(|_| !wait_for_ready) {
                return Err(status.clone());
            }
            for (category, per_million) in &view.drops {
                if self.chance(*per_million) {
                    if let Some(load) = &view.load {
                        load.dropped(category);
                    }
                    return Err(Status::unavailable(format!(
                        "request dropped by xDS overload policy {category:?}"
                    )));
                }
            }
        }
        let hash = view.hashes.then(|| {
            hash_request(&forward.hash, metadata, self.channel_hash)
                .unwrap_or_else(|| self.rng.below(u64::MAX))
        });
        Ok(Pick {
            view,
            service_config: routes
                .service_configs
                .get(index)
                .cloned()
                .unwrap_or_default(),
            // Zero on the route removes the listener's limit (A31).
            timeout: forward
                .max_stream_duration
                .or(routes.listener.max_stream_duration)
                .filter(|limit| !limit.is_zero()),
            hash,
            fault,
            session: session.map(|session| session.settle(name)),
            hostnames: view
                .hostnames
                .as_ref()
                .filter(|_| forward.auto_host_rewrite && routes.trusted)
                .cloned(),
        })
    }

    fn chance(&self, per_million: u32) -> bool {
        chance(&self.rng, per_million)
    }

    fn matches(&self, route: &Route, path: &str, metadata: &Metadata) -> bool {
        route_matches(route, path, |name| header_value(metadata, name), &self.rng)
    }

    /// Evaluate the fault filters.
    fn faults(
        &self,
        listener: &Listener,
        host: &VirtualHost,
        route: &Route,
        cluster: &WeightedCluster,
        metadata: &Metadata,
    ) -> FaultPlan {
        let mut plan = FaultPlan::default();
        for (name, base) in &listener.faults {
            let fault = match filter_override(name, host, route, cluster) {
                Some(None) => None,
                Some(Some(Filter::Fault(fault))) => Some(fault),
                // An override of another type does not apply.
                Some(Some(Filter::Rbac(_) | Filter::Session(_))) | None => Some(base),
            };
            if let Some(fault) = fault {
                self.inject(fault, metadata, &mut plan);
            }
        }
        plan
    }

    fn inject(&self, fault: &Fault, metadata: &Metadata, plan: &mut FaultPlan) {
        let header = |name: &str| metadata.get(name)?.trim().parse::<u32>().ok();
        // A percentage header can lower the configured share, never raise it.
        let share = |configured: u32, name: &str| {
            header(name).map_or(configured, |percent| {
                percent.saturating_mul(10_000).min(configured)
            })
        };
        let delay = fault.delay.as_ref().and_then(|delay| match delay.fixed {
            Some(fixed) => Some((fixed, delay.per_million)),
            None => Some((
                Duration::from_millis(header("x-envoy-fault-delay-request")?.into()),
                share(delay.per_million, "x-envoy-fault-delay-request-percentage"),
            )),
        });
        let abort = fault.abort.as_ref().and_then(|abort| match abort.code {
            Some(code) => Some((code, abort.per_million)),
            None => {
                let code = match header("x-envoy-fault-abort-grpc-request") {
                    Some(code) => Code::from_i32(i32::try_from(code).unwrap_or(2)),
                    None => code_from_http(header("x-envoy-fault-abort-request")?),
                };
                Some((
                    code,
                    share(abort.per_million, "x-envoy-fault-abort-request-percentage"),
                ))
            }
        });
        let delay = delay.filter(|(_, share)| self.chance(*share));
        let abort = abort.filter(|(code, share)| *code != Code::Ok && self.chance(*share));
        if delay.is_none() && abort.is_none() {
            return;
        }
        let active = match fault.max_active {
            None => None,
            // The limit covers the process, across every channel (A33).
            Some(max) => match InFlight::enter(active_faults(), max) {
                Some(active) => Some(active),
                None => return,
            },
        };
        if let Some((delay, _)) = delay {
            plan.delay = Some((delay, active));
        }
        if let Some((code, _)) = abort {
            plan.abort = Some(Status::new(code, "RPC terminated due to fault injection"));
        }
    }
}

/// The override for a filter. The most specific one wins: cluster, then
/// route, then virtual host (A39). `Some(None)` disables the filter.
fn filter_override<'a>(
    name: &str,
    host: &'a VirtualHost,
    route: &'a Route,
    cluster: &'a WeightedCluster,
) -> Option<Option<&'a Filter>> {
    [&cluster.overrides, &route.overrides, &host.overrides]
        .into_iter()
        .find_map(|overrides| overrides.get(name))
        .map(Option::as_ref)
}

/// The session of a request, if a filter keeps sessions for its path. The
/// last such filter decides.
fn session(
    listener: &Listener,
    host: &VirtualHost,
    route: &Route,
    cluster: &WeightedCluster,
    path: &str,
    metadata: &Metadata,
) -> Option<Affinity> {
    listener.sessions.iter().rev().find_map(|(name, base)| {
        let session = match filter_override(name, host, route, cluster) {
            Some(None) => None,
            Some(Some(Filter::Session(session))) => session.as_ref(),
            Some(Some(Filter::Fault(_) | Filter::Rbac(_))) | None => base.as_ref(),
        }?;
        let session = Arc::clone(session);
        session
            .covers(path)
            .then(|| Affinity::new(session, metadata))
    })
}

fn active_faults() -> &'static Arc<AtomicU32> {
    static ACTIVE: std::sync::OnceLock<Arc<AtomicU32>> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(Arc::default)
}

/// A channel that rejects its one call with `status`, so that the failure
/// takes the usual path through observers and logs.
fn failing(root: &Channel, status: Status) -> Channel {
    let mut local = ChannelLocal::clone(&root.local);
    local.interceptors =
        Arc::from([Arc::new(move |_: &mut Outgoing<'_>| Err(status.clone()))
            as crate::interceptor::ClientHook]);
    local.xds = Some(Routed {
        limit: None,
        hash: None,
        loads: None,
        session: None,
        hostnames: None,
    });
    Channel {
        inner: Arc::clone(&root.inner),
        local: Arc::new(local),
    }
}

fn chance(rng: &SharedRng, per_million: u32) -> bool {
    per_million > 0 && rng.below(1_000_000) < u64::from(per_million)
}

pub(super) fn route_matches<'a>(
    route: &Route,
    path: &str,
    header: impl Fn(&str) -> Option<Cow<'a, str>>,
    rng: &SharedRng,
) -> bool {
    path_matches(&route.path, path)
        && route
            .headers
            .iter()
            .all(|rule| header_matches(rule, header(&rule.name)))
        && route.fraction.is_none_or(|share| chance(rng, share))
}

fn path_matches(rule: &PathMatcher, path: &str) -> bool {
    let starts = |value: &str, prefix: &str, ignore_case: bool| {
        if ignore_case {
            value
                .as_bytes()
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
        } else {
            value.starts_with(prefix)
        }
    };
    match rule {
        PathMatcher::Prefix { value, ignore_case } => starts(path, value, *ignore_case),
        PathMatcher::Regex(pattern) => pattern.matches(path),
        PathMatcher::Exact { value, ignore_case } => {
            path.len() == value.len() && starts(path, value, *ignore_case)
        }
    }
}

/// All values of a header, joined the way HTTP joins them.
pub(super) fn header_value<'a>(metadata: &'a Metadata, name: &str) -> Option<Cow<'a, str>> {
    // Binary headers never match. The content type is fixed (A28).
    if name.ends_with("-bin") {
        return None;
    }
    if name == "content-type" {
        return Some(Cow::Borrowed("application/grpc"));
    }
    let mut values = metadata.get_all(name);
    let first = values.next()?;
    let Some(second) = values.next() else {
        return Some(Cow::Borrowed(first));
    };
    let mut joined = format!("{first},{second}");
    for value in values {
        joined.push(',');
        joined.push_str(value);
    }
    Some(Cow::Owned(joined))
}

pub(super) fn header_matches(rule: &HeaderMatcher, value: Option<Cow<'_, str>>) -> bool {
    let hit = match (&rule.value, value) {
        (HeaderValueMatcher::Present(want), value) => *want == value.is_some(),
        // An absent header fails the rule whether or not it is inverted.
        (_, None) => return false,
        (HeaderValueMatcher::Range { start, end }, Some(value)) => value
            .parse::<i64>()
            .is_ok_and(|value| (*start..*end).contains(&value)),
        (HeaderValueMatcher::Text(rule), Some(value)) => rule.matches(&value),
    };
    hit != rule.invert
}

/// Combine the hash policies, as Envoy does.
fn hash_request(
    policies: &[super::resource::HashPolicy],
    metadata: &Metadata,
    channel: u64,
) -> Option<u64> {
    let mut hash: Option<u64> = None;
    for policy in policies {
        let next = match &policy.source {
            HashSource::ChannelId => Some(channel),
            HashSource::Header { name, rewrite } => {
                header_value(metadata, name).map(|value| match rewrite {
                    Some(rewrite) => xxh64(rewrite.apply(&value).as_bytes(), 0),
                    None => xxh64(value.as_bytes(), 0),
                })
            }
        };
        let Some(next) = next else {
            continue;
        };
        hash = Some(hash.map_or(next, |hash| hash.rotate_left(1) ^ next));
        if policy.terminal {
            break;
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A certificate for one name says nothing about another (A81).
    #[test]
    fn the_applications_tls_settings_limit_the_authority() {
        let address: SocketAddr = "10.0.0.1:443".parse().expect("address");
        let routed = |verified: Option<&str>| Routed {
            limit: None,
            hash: None,
            loads: None,
            session: None,
            hostnames: Some(Arc::new(Names {
                by_address: [(address, Authority::from_static("shop.example:443"))].into(),
                verified: verified.map(str::to_owned),
            })),
        };
        let to = ResolvedAddress::Tcp(address);
        for verified in [None, Some("shop.example"), Some("SHOP.example")] {
            let authority = routed(verified).authority(&to).expect("allowed");
            assert_eq!(authority.expect("name"), "shop.example:443");
        }
        let status = routed(Some("other.example")).authority(&to);
        assert_eq!(status.expect_err("refused").code(), Code::Unavailable);
        let elsewhere = ResolvedAddress::Tcp("10.0.0.2:443".parse().expect("address"));
        let authority = routed(None).authority(&elsewhere).expect("allowed");
        assert_eq!(authority, None);
    }
}
