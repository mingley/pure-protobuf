//! Validated xDS resources.
//!
//! Each `parse_*` function turns one Envoy v3 message into the part gRPC
//! uses, or returns the reason the resource must be rejected. Rejecting is
//! the safe answer whenever ignoring a field would weaken security or route
//! a request somewhere the control plane did not ask for.

use super::inbound::{self, Inbound};
use super::lrs::{LocalityId, MetricFilter};
use super::pattern::{Pattern, Rewrite};
use super::proto::envoy::config::cluster::v3 as cluster_pb;
use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::config::endpoint::v3 as endpoint_pb;
use super::proto::envoy::config::listener::v3 as listener_pb;
use super::proto::envoy::config::route::v3 as route_pb;
use super::proto::envoy::extensions::clusters::aggregate::v3 as aggregate_pb;
use super::proto::envoy::extensions::filters::http::fault::v3 as fault_pb;
use super::proto::envoy::extensions::filters::network::http_connection_manager::v3 as hcm_pb;
use super::proto::envoy::extensions::load_balancing_policies as lb_pb;
use super::proto::envoy::service::discovery::v3 as discovery_pb;
use super::proto::envoy::r#type::matcher::v3 as matcher_pb;
use super::proto::envoy::r#type::v3 as type_pb;
use super::proto::{udpa, xds};
use super::rbac::{self, Rbac};
use super::security::{self, Security};
use super::session::{self, Session};
use crate::service_config::{LbPolicyConfig, MethodConfig, RetryPolicy, ServiceConfig};
use crate::status::Code;
use http::uri::Authority;
use pbrs::prelude::*;
use pbrs::rt::LazyStr;
use pbrs::{MapView, ProtoStr, wkt};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Why a resource was rejected. The text goes back to the control plane.
pub(super) type Invalid = String;

/// The four resource types a client reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Kind {
    Listener,
    Route,
    Cluster,
    Endpoints,
}

impl Kind {
    pub(super) const ALL: [Self; 4] = [Self::Listener, Self::Route, Self::Cluster, Self::Endpoints];

    pub(super) const fn type_url(self) -> &'static str {
        match self {
            Self::Listener => "type.googleapis.com/envoy.config.listener.v3.Listener",
            Self::Route => "type.googleapis.com/envoy.config.route.v3.RouteConfiguration",
            Self::Cluster => "type.googleapis.com/envoy.config.cluster.v3.Cluster",
            Self::Endpoints => "type.googleapis.com/envoy.config.endpoint.v3.ClusterLoadAssignment",
        }
    }

    pub(super) fn from_type_url(url: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.type_url() == url)
    }

    /// A state-of-the-world response lists every listener and cluster, so a
    /// missing one was deleted. Routes and endpoints may arrive in parts.
    pub(super) const fn absence_deletes(self) -> bool {
        matches!(self, Self::Listener | Self::Cluster)
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Listener => "listener",
            Self::Route => "route configuration",
            Self::Cluster => "cluster",
            Self::Endpoints => "endpoints",
        }
    }
}

/// One accepted resource.
#[derive(Clone, Debug)]
pub(super) enum Resource {
    /// For clients: where requests to one service go.
    Listener(Arc<Listener>),
    /// For servers: how one listening address treats connections.
    Inbound(Arc<Inbound>),
    Route(Arc<RouteConfig>),
    Cluster(Arc<Cluster>),
    Endpoints(Arc<Endpoints>),
}

#[derive(Debug, PartialEq)]
pub(super) struct Listener {
    pub(super) routes: RouteSource,
    /// Applies to routes that set no limit of their own.
    pub(super) max_stream_duration: Option<Duration>,
    /// Fault filters in chain order, as `(instance name, config)`.
    pub(super) faults: Vec<(String, Arc<Fault>)>,
    /// Session filters, likewise. `None` keeps no sessions.
    pub(super) sessions: Vec<(String, Option<Arc<Session>>)>,
}

#[derive(Debug, PartialEq)]
pub(super) enum RouteSource {
    Named(String),
    Inline(Arc<RouteConfig>),
}

#[derive(Debug, PartialEq)]
pub(super) struct RouteConfig {
    pub(super) virtual_hosts: Vec<VirtualHost>,
}

/// The settings of one HTTP filter.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Filter {
    /// Clients only.
    Fault(Arc<Fault>),
    /// Servers only. `None` allows every request.
    Rbac(Option<Arc<Rbac>>),
    /// Clients only. `None` keeps no sessions.
    Session(Option<Arc<Session>>),
}

/// Filter overrides by filter instance name. `None` disables the filter.
pub(super) type Overrides = BTreeMap<String, Option<Filter>>;

/// Which end of a connection reads a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Client,
    Server,
}

#[derive(Debug, PartialEq)]
pub(super) struct VirtualHost {
    /// Lower case.
    pub(super) domains: Vec<String>,
    pub(super) routes: Vec<Route>,
    pub(super) overrides: Overrides,
}

#[derive(Debug, PartialEq)]
pub(super) struct Route {
    pub(super) path: PathMatcher,
    pub(super) headers: Vec<HeaderMatcher>,
    /// Match this many requests per million.
    pub(super) fraction: Option<u32>,
    pub(super) action: Action,
    pub(super) overrides: Overrides,
}

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Forward(Forward),
    /// Handle the request here. Valid on a server only.
    Handle,
    /// Requests that match fail.
    Unsupported,
}

#[derive(Debug, PartialEq)]
pub(super) struct Forward {
    pub(super) clusters: Vec<WeightedCluster>,
    /// `Some(ZERO)` removes the listener's limit.
    pub(super) max_stream_duration: Option<Duration>,
    pub(super) retry: Option<RetrySettings>,
    pub(super) hash: Vec<HashPolicy>,
    /// Send the endpoint's hostname as the authority (A81).
    pub(super) auto_host_rewrite: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct WeightedCluster {
    pub(super) name: String,
    pub(super) weight: u32,
    pub(super) overrides: Overrides,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RetrySettings {
    codes: BTreeSet<Code>,
    retries: u32,
    base: Duration,
    max: Duration,
}

impl RetrySettings {
    /// The equivalent A6 policy, applied to every method on the route.
    pub(super) fn service_config(&self) -> Option<ServiceConfig> {
        if self.codes.is_empty() {
            return None;
        }
        Some(ServiceConfig::for_every_method(MethodConfig {
            retry_policy: Some(RetryPolicy {
                max_attempts: self.retries.saturating_add(1).min(5),
                initial_backoff: self.base,
                max_backoff: self.max,
                backoff_multiplier: 2.0,
                per_attempt_recv_timeout: None,
                retryable_status_codes: self.codes.clone(),
            }),
            ..MethodConfig::default()
        }))
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct HashPolicy {
    pub(super) source: HashSource,
    pub(super) terminal: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum HashSource {
    Header {
        name: String,
        rewrite: Option<Rewrite>,
    },
    ChannelId,
}

#[derive(Debug, PartialEq)]
pub(super) enum PathMatcher {
    Prefix { value: String, ignore_case: bool },
    Exact { value: String, ignore_case: bool },
    Regex(Pattern),
}

#[derive(Debug, PartialEq)]
pub(super) struct HeaderMatcher {
    pub(super) name: String,
    pub(super) value: HeaderValueMatcher,
    pub(super) invert: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum HeaderValueMatcher {
    Present(bool),
    Range { start: i64, end: i64 },
    Text(TextMatcher),
}

#[derive(Debug, PartialEq)]
pub(super) struct TextMatcher {
    pub(super) pattern: TextPattern,
    pub(super) ignore_case: bool,
}

impl TextMatcher {
    pub(super) fn matches(&self, value: &str) -> bool {
        let value = if self.ignore_case {
            Cow::Owned(value.to_ascii_lowercase())
        } else {
            Cow::Borrowed(value)
        };
        match &self.pattern {
            TextPattern::Exact(want) => *value == **want,
            TextPattern::Prefix(want) => value.starts_with(want.as_str()),
            TextPattern::Suffix(want) => value.ends_with(want.as_str()),
            TextPattern::Contains(want) => value.contains(want.as_str()),
            TextPattern::Regex(pattern) => pattern.matches(&value),
        }
    }
}

/// Patterns are lower case when the matcher ignores case.
#[derive(Debug, PartialEq)]
pub(super) enum TextPattern {
    Exact(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
    Regex(Pattern),
}

/// A33 fault injection.
#[derive(Debug, PartialEq)]
pub(super) struct Fault {
    pub(super) delay: Option<FaultDelay>,
    pub(super) abort: Option<FaultAbort>,
    pub(super) max_active: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub(super) struct FaultDelay {
    /// `None` reads the delay from request headers.
    pub(super) fixed: Option<Duration>,
    pub(super) per_million: u32,
}

#[derive(Debug, PartialEq)]
pub(super) struct FaultAbort {
    /// `None` reads the status from request headers.
    pub(super) code: Option<Code>,
    pub(super) per_million: u32,
}

#[derive(Debug, PartialEq)]
pub(super) struct Cluster {
    pub(super) discovery: Discovery,
    /// Service config `loadBalancingConfig` list for the endpoints.
    pub(super) lb_policy: Value,
    /// Split traffic by locality weight before `lb_policy` picks.
    pub(super) by_locality: bool,
    /// Service config `outlier_detection` settings, without a child policy.
    pub(super) outlier: Option<Value>,
    pub(super) max_requests: u32,
    /// Connections that each endpoint may have (gRFC A105).
    pub(super) max_connections: Option<u32>,
    /// TLS for connections to the endpoints. `None` leaves it to the
    /// application.
    pub(super) security: Option<Arc<Security>>,
    /// Report load to the server that sent this cluster.
    pub(super) report_load: bool,
    pub(super) load_metrics: MetricFilter,
    pub(super) session_hosts: SessionHosts,
}

/// The endpoint states that an existing session may stay with (A55).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SessionHosts {
    unknown: bool,
    healthy: bool,
    draining: bool,
}

impl Default for SessionHosts {
    fn default() -> Self {
        Self {
            unknown: true,
            healthy: true,
            draining: false,
        }
    }
}

impl SessionHosts {
    pub(super) const fn allow(self, health: Health) -> bool {
        match health {
            Health::Unknown => self.unknown,
            Health::Healthy => self.healthy,
            Health::Draining => self.draining,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Discovery {
    /// The endpoint resource name, or `None` to use the cluster's name.
    Endpoints(Option<String>),
    /// `host:port`.
    Dns(String),
    Aggregate(Vec<String>),
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Endpoints {
    /// Index is the priority. Every level holds at least one locality.
    pub(super) priorities: Vec<Vec<Locality>>,
    /// `(category, drops per million)`, applied in order.
    pub(super) drops: Vec<(String, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Locality {
    pub(super) name: Arc<str>,
    pub(super) id: LocalityId,
    pub(super) weight: u32,
    /// The endpoints that can take traffic, and those that finish sessions.
    pub(super) endpoints: Vec<Endpoint>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Endpoint {
    pub(super) address: SocketAddr,
    pub(super) alternates: Vec<SocketAddr>,
    pub(super) weight: u32,
    pub(super) health: Health,
    /// What `ring_hash` hashes instead of the address (A76).
    pub(super) hash_key: Option<Arc<str>>,
    /// The authority for requests that ask for it (A81).
    pub(super) hostname: Option<Authority>,
}

impl Endpoint {
    pub(super) const fn new(address: SocketAddr) -> Self {
        Self {
            address,
            alternates: Vec::new(),
            weight: 1,
            health: Health::Unknown,
            hash_key: None,
            hostname: None,
        }
    }
}

/// The health states of endpoints that a client keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Health {
    Unknown,
    Healthy,
    /// Takes no new sessions.
    Draining,
}

/// Unwrap and validate one resource from a response. The name is returned
/// with the error whenever it could be read, so one bad resource does not
/// hide the others.
pub(super) fn parse(kind: Kind, any: &wkt::Any) -> (Option<String>, Result<Resource, Invalid>) {
    let wrapped;
    let mut name = None;
    let mut body = any;
    if url_is(any, "envoy.service.discovery.v3.Resource") {
        match discovery_pb::Resource::parse(any.value()) {
            Ok(message) => wrapped = message,
            Err(error) => return (None, Err(format!("bad Resource wrapper: {error}"))),
        }
        name = Some(text(wrapped.name())).filter(|name| !name.is_empty());
        body = wrapped.resource().0;
    }
    if body.type_url().to_str().ok().and_then(Kind::from_type_url) != Some(kind) {
        return (
            name,
            Err(format!(
                "unexpected resource type {:?}",
                text(body.type_url())
            )),
        );
    }
    let bytes = body.value();
    macro_rules! resource {
        ($message:ty, $name:ident, $parse:expr, $variant:ident) => {
            match <$message>::parse(bytes) {
                Err(error) => (name, Err(format!("cannot decode resource: {error}"))),
                Ok(message) => {
                    let own = text(message.$name());
                    if own.is_empty() {
                        return (name, Err("resource has no name".to_owned()));
                    }
                    let parsed = $parse(&message).map(|value| Resource::$variant(Arc::new(value)));
                    (Some(own), parsed)
                }
            }
        };
    }
    match kind {
        Kind::Listener => match listener_pb::Listener::parse(bytes) {
            Err(error) => (name, Err(format!("cannot decode resource: {error}"))),
            Ok(message) => {
                let own = text(message.name());
                if own.is_empty() {
                    return (name, Err("resource has no name".to_owned()));
                }
                let parsed = if message.has_api_listener() || !message.has_address() {
                    parse_listener(&message).map(|value| Resource::Listener(Arc::new(value)))
                } else {
                    inbound::parse(&message, bytes).map(|value| Resource::Inbound(Arc::new(value)))
                };
                (Some(own), parsed)
            }
        },
        Kind::Route => resource!(route_pb::RouteConfiguration, name, parse_routes, Route),
        Kind::Cluster => resource!(cluster_pb::Cluster, name, parse_cluster, Cluster),
        Kind::Endpoints => resource!(
            endpoint_pb::ClusterLoadAssignment,
            cluster_name,
            parse_endpoints,
            Endpoints
        ),
    }
}

pub(super) fn text(value: &ProtoStr) -> String {
    value.to_cow_lossy().into_owned()
}

pub(super) fn url_is(any: &wkt::Any, name: &str) -> bool {
    any.type_url()
        .to_str()
        .is_ok_and(|url| url.rsplit('/').next() == Some(name))
}

pub(super) fn decode<M: pbrs::Parse + Default>(any: &wkt::Any, what: &str) -> Result<M, Invalid> {
    M::parse(any.value()).map_err(|error| format!("cannot decode {what}: {error}"))
}

pub(super) fn duration(value: &wkt::Duration, what: &str) -> Result<Duration, Invalid> {
    let bad = || format!("{what} must be a valid duration that is not negative");
    // The protobuf range is about 10,000 years.
    if value.seconds() > 315_576_000_000 {
        return Err(bad());
    }
    let seconds = u64::try_from(value.seconds()).map_err(|_| bad())?;
    let nanos = u32::try_from(value.nanos()).map_err(|_| bad())?;
    if nanos > 999_999_999 {
        return Err(bad());
    }
    Ok(Duration::new(seconds, nanos))
}

fn from_this_server(source: &core_pb::ConfigSource) -> bool {
    source.has_ads() || source.has_self()
}

fn per_million(value: &type_pb::FractionalPercent) -> Result<u32, Invalid> {
    let scale = match value.denominator() {
        type_pb::fractional_percent::DenominatorType::Hundred => 10_000,
        type_pb::fractional_percent::DenominatorType::TenThousand => 100,
        type_pb::fractional_percent::DenominatorType::Million => 1,
        other => return Err(format!("unknown percent denominator {}", other.0)),
    };
    Ok(value.numerator().saturating_mul(scale).min(1_000_000))
}

// Listener.

fn parse_listener(listener: &listener_pb::Listener) -> Result<Listener, Invalid> {
    if !listener.has_api_listener() {
        return Err("listener has no api_listener".to_owned());
    }
    let manager = parse_manager(&listener.api_listener().api_listener(), Side::Client)?;
    let mut faults = Vec::new();
    let mut sessions = Vec::new();
    for (name, filter) in manager.filters {
        match filter {
            Filter::Fault(fault) => faults.push((name, fault)),
            Filter::Session(session) => sessions.push((name, session)),
            Filter::Rbac(_) => {}
        }
    }
    Ok(Listener {
        routes: manager.routes,
        max_stream_duration: manager.max_stream_duration,
        faults,
        sessions,
    })
}

/// The parts of an `HttpConnectionManager` that gRPC reads.
pub(super) struct Manager {
    pub(super) routes: RouteSource,
    max_stream_duration: Option<Duration>,
    /// In chain order, by instance name.
    pub(super) filters: Vec<(String, Filter)>,
}

pub(super) fn parse_manager(any: &wkt::Any, side: Side) -> Result<Manager, Invalid> {
    if !url_is(
        any,
        "envoy.extensions.filters.network.http_connection_manager.v3.HttpConnectionManager",
    ) {
        return Err(format!(
            "unsupported network filter type {:?}",
            text(any.type_url())
        ));
    }
    let hcm: hcm_pb::HttpConnectionManager = decode(any, "HttpConnectionManager")?;
    if hcm.xff_num_trusted_hops() != 0 {
        return Err("xff_num_trusted_hops must be zero".to_owned());
    }
    if !hcm.original_ip_detection_extensions().is_empty() {
        return Err("original_ip_detection_extensions must be empty".to_owned());
    }
    let routes = if hcm.has_rds() {
        if !from_this_server(&hcm.rds().config_source()) {
            return Err("rds.config_source must be ads or self".to_owned());
        }
        let name = text(hcm.rds().route_config_name());
        if name.is_empty() {
            return Err("rds.route_config_name is empty".to_owned());
        }
        RouteSource::Named(name)
    } else if hcm.has_route_config() {
        RouteSource::Inline(Arc::new(parse_routes(&hcm.route_config())?))
    } else {
        return Err("HttpConnectionManager has no supported route_specifier".to_owned());
    };
    let options = hcm.common_http_protocol_options();
    let max_stream_duration = options
        .max_stream_duration_opt()
        .map(|value| duration(&value, "max_stream_duration"))
        .transpose()?
        .filter(|limit| !limit.is_zero());
    Ok(Manager {
        routes,
        max_stream_duration,
        filters: parse_filters(&hcm, side)?,
    })
}

const ROUTER: &str = "envoy.extensions.filters.http.router.v3.Router";
const FAULT: &str = "envoy.extensions.filters.http.fault.v3.HTTPFault";

const RBAC: &str = "envoy.extensions.filters.http.rbac.v3.RBAC";
const RBAC_OVERRIDE: &str = "envoy.extensions.filters.http.rbac.v3.RBACPerRoute";

/// The router must come last and nowhere else (A39).
fn parse_filters(
    hcm: &hcm_pb::HttpConnectionManager,
    side: Side,
) -> Result<Vec<(String, Filter)>, Invalid> {
    let mut filters = Vec::new();
    let mut names = HashSet::new();
    let mut ends_in_router = false;
    for filter in hcm.http_filters() {
        let name = text(filter.name());
        if name.is_empty() {
            return Err("HTTP filter has no name".to_owned());
        }
        let config = filter.typed_config();
        if !names.insert(name.clone()) {
            return Err(format!("duplicate HTTP filter {name:?}"));
        }
        // A filter that exists only on the other side counts as unknown (A39).
        let known = url_is(&config, ROUTER)
            || match side {
                Side::Client => url_is(&config, FAULT) || session::is_filter(&config),
                Side::Server => url_is(&config, RBAC),
            };
        if !known && filter.is_optional() {
            continue;
        }
        if ends_in_router {
            return Err("the router must be the last HTTP filter".to_owned());
        }
        if url_is(&config, ROUTER) {
            ends_in_router = true;
        } else if known {
            let filter = match side {
                Side::Client if session::is_filter(&config) => {
                    Filter::Session(session::parse(&config)?)
                }
                Side::Client => Filter::Fault(Arc::new(parse_fault(&config)?)),
                Side::Server => Filter::Rbac(rbac::parse(&config)?),
            };
            filters.push((name, filter));
        } else {
            return Err(format!(
                "HTTP filter {name:?} has unsupported type {:?}",
                text(config.type_url())
            ));
        }
    }
    if !ends_in_router {
        return Err("the last HTTP filter must be the router".to_owned());
    }
    Ok(filters)
}

fn parse_overrides(configs: MapView<'_, LazyStr, wkt::Any>) -> Result<Overrides, Invalid> {
    let mut out = Overrides::new();
    for (name, any) in configs.iter() {
        let name = text(name);
        let any: &wkt::Any = &any;
        let wrapper;
        let mut config = any;
        let mut optional = false;
        if url_is(any, "envoy.config.route.v3.FilterConfig") {
            wrapper = decode::<route_pb::FilterConfig>(any, "FilterConfig")?;
            if wrapper.disabled() {
                out.insert(name, None);
                continue;
            }
            optional = wrapper.is_optional();
            config = wrapper.config().0;
        }
        if url_is(config, FAULT) {
            out.insert(name, Some(Filter::Fault(Arc::new(parse_fault(config)?))));
        } else if url_is(config, RBAC_OVERRIDE) {
            out.insert(name, Some(Filter::Rbac(rbac::parse_override(config)?)));
        } else if session::is_override(config) {
            let session = session::parse_override(config)?;
            out.insert(name, Some(Filter::Session(session)));
        } else if url_is(config, ROUTER) {
            return Err(format!(
                "filter override {name:?}: the router has no overrides"
            ));
        } else if !optional {
            return Err(format!(
                "filter override {name:?} has unsupported type {:?}",
                text(config.type_url())
            ));
        }
    }
    Ok(out)
}

fn parse_fault(any: &wkt::Any) -> Result<Fault, Invalid> {
    let fault: fault_pb::HTTPFault = decode(any, "HTTPFault")?;
    let delay = if fault.has_delay() {
        let delay = fault.delay();
        let fixed = if delay.has_fixed_delay() {
            Some(duration(&delay.fixed_delay(), "fault fixed_delay")?)
        } else if delay.has_header_delay() {
            None
        } else {
            return Err("fault delay has no source".to_owned());
        };
        Some(FaultDelay {
            fixed,
            per_million: per_million(&delay.percentage())?,
        })
    } else {
        None
    };
    let abort = if fault.has_abort() {
        let abort = fault.abort();
        let code = if abort.has_grpc_status() {
            let raw = abort.grpc_status();
            if raw > 16 {
                return Err(format!("fault grpc_status {raw} is not a gRPC code"));
            }
            Some(Code::from_i32(i32::try_from(raw).unwrap_or(2)))
        } else if abort.has_http_status() {
            Some(code_from_http(abort.http_status()))
        } else if abort.has_header_abort() {
            None
        } else {
            return Err("fault abort has no source".to_owned());
        };
        Some(FaultAbort {
            code,
            per_million: per_million(&abort.percentage())?,
        })
    } else {
        None
    };
    Ok(Fault {
        delay,
        abort,
        max_active: fault.max_active_faults_opt().map(|limit| limit.value()),
    })
}

/// The mapping A33 uses for injected HTTP statuses.
pub(super) fn code_from_http(status: u32) -> Code {
    match status {
        400 => Code::Internal,
        401 => Code::Unauthenticated,
        403 => Code::PermissionDenied,
        404 => Code::Unimplemented,
        429 | 502 | 503 | 504 => Code::Unavailable,
        _ => Code::Unknown,
    }
}

// Routes.

pub(super) fn parse_routes(config: &route_pb::RouteConfiguration) -> Result<RouteConfig, Invalid> {
    let mut virtual_hosts = Vec::new();
    for host in config.virtual_hosts() {
        let retry = parse_retry(host.retry_policy_opt().as_deref())?;
        let mut routes = Vec::new();
        for route in host.routes() {
            if let Some(route) = parse_route(&route, retry.as_ref())
                .map_err(|error| format!("virtual host {:?}: {error}", text(host.name())))?
            {
                routes.push(route);
            }
        }
        virtual_hosts.push(VirtualHost {
            domains: host
                .domains()
                .into_iter()
                .map(|domain| text(domain).to_lowercase())
                .collect(),
            routes,
            overrides: parse_overrides(host.typed_per_filter_config())?,
        });
    }
    Ok(RouteConfig { virtual_hosts })
}

/// `Ok(None)` skips a route that A28 tells clients to ignore.
fn parse_route(
    route: &route_pb::Route,
    host_retry: Option<&RetrySettings>,
) -> Result<Option<Route>, Invalid> {
    if !route.has_match() {
        return Err("route has no match".to_owned());
    }
    let rule = route.r#match();
    if !rule.query_parameters().is_empty() {
        return Ok(None);
    }
    let ignore_case = rule.has_case_sensitive() && !rule.case_sensitive().value();
    let fold = |value: &ProtoStr| {
        let value = text(value);
        if ignore_case {
            value.to_ascii_lowercase()
        } else {
            value
        }
    };
    let path = if rule.has_prefix() {
        PathMatcher::Prefix {
            value: fold(rule.prefix()),
            ignore_case,
        }
    } else if rule.has_path() {
        PathMatcher::Exact {
            value: fold(rule.path()),
            ignore_case,
        }
    } else if rule.has_safe_regex() {
        // `case_sensitive` does not apply to a regex.
        PathMatcher::Regex(Pattern::new(text(rule.safe_regex().regex()))?)
    } else {
        return Err("route has no supported path matcher".to_owned());
    };
    let headers = rule
        .headers()
        .into_iter()
        .map(|rule| parse_header_matcher(&rule))
        .collect::<Result<_, _>>()?;
    let fraction = rule
        .runtime_fraction_opt()
        .map(|fraction| per_million(&fraction.default_value()))
        .transpose()?;
    let action = if route.has_route() {
        match parse_forward(&route.route(), host_retry)? {
            Some(forward) => Action::Forward(forward),
            None => return Ok(None),
        }
    } else if route.has_non_forwarding_action() {
        Action::Handle
    } else {
        Action::Unsupported
    };
    Ok(Some(Route {
        path,
        headers,
        fraction,
        action,
        overrides: parse_overrides(route.typed_per_filter_config())?,
    }))
}

fn parse_forward(
    action: &route_pb::RouteAction,
    host_retry: Option<&RetrySettings>,
) -> Result<Option<Forward>, Invalid> {
    let mut clusters = Vec::new();
    if action.has_cluster() {
        clusters.push(WeightedCluster {
            name: text(action.cluster()),
            weight: 1,
            overrides: Overrides::new(),
        });
    } else if action.has_weighted_clusters() {
        let mut total = 0u32;
        for cluster in action.weighted_clusters().clusters() {
            let weight = cluster.weight().value();
            if weight == 0 {
                continue;
            }
            total = total
                .checked_add(weight)
                .ok_or("total weight of clusters exceeds the uint32 range")?;
            clusters.push(WeightedCluster {
                name: text(cluster.name()),
                weight,
                overrides: parse_overrides(cluster.typed_per_filter_config())?,
            });
        }
        if clusters.is_empty() {
            return Err("weighted_clusters has no cluster with weight".to_owned());
        }
    } else {
        return Ok(None);
    }
    if clusters.iter().any(|cluster| cluster.name.is_empty()) {
        return Err("route names an empty cluster".to_owned());
    }
    let limits = action.max_stream_duration();
    let max_stream_duration = limits
        .grpc_timeout_header_max_opt()
        .or_else(|| limits.max_stream_duration_opt())
        .map(|value| duration(&value, "max_stream_duration"))
        .transpose()?;
    let mut hash = Vec::new();
    for policy in action.hash_policy() {
        let source = if policy.has_header() {
            let header = policy.header();
            let rewrite = header
                .regex_rewrite_opt()
                .map(|rule| Rewrite::new(&text(rule.pattern().regex()), &text(rule.substitution())))
                .transpose()?;
            HashSource::Header {
                name: text(header.header_name()).to_ascii_lowercase(),
                rewrite,
            }
        } else if policy.has_filter_state()
            && policy.filter_state().key().as_bytes() == b"io.grpc.channel_id"
        {
            HashSource::ChannelId
        } else {
            continue;
        };
        hash.push(HashPolicy {
            source,
            terminal: policy.terminal(),
        });
    }
    Ok(Some(Forward {
        clusters,
        max_stream_duration,
        retry: parse_retry(action.retry_policy_opt().as_deref())?.or_else(|| host_retry.cloned()),
        hash,
        auto_host_rewrite: action.has_auto_host_rewrite() && action.auto_host_rewrite().value(),
    }))
}

fn parse_retry(policy: Option<&route_pb::RetryPolicy>) -> Result<Option<RetrySettings>, Invalid> {
    let Some(policy) = policy else {
        return Ok(None);
    };
    let codes = text(policy.retry_on())
        .to_ascii_lowercase()
        .split(',')
        .filter_map(|name| {
            Some(match name.trim() {
                "cancelled" => Code::Cancelled,
                "deadline-exceeded" => Code::DeadlineExceeded,
                "internal" => Code::Internal,
                "resource-exhausted" => Code::ResourceExhausted,
                "unavailable" => Code::Unavailable,
                _ => return None,
            })
        })
        .collect();
    let retries = policy.num_retries_opt().map_or(1, |count| count.value());
    if retries == 0 {
        return Err("retry_policy.num_retries must be at least 1".to_owned());
    }
    let backoff = policy.retry_back_off();
    let positive = |value: Option<&wkt::Duration>, what: &str| {
        value
            .map(|value| duration(value, what))
            .transpose()
            .and_then(|value| match value {
                Some(Duration::ZERO) => Err(format!("{what} must be positive")),
                other => Ok(other),
            })
    };
    let base = if policy.has_retry_back_off() {
        positive(
            backoff.base_interval_opt().as_deref(),
            "retry base_interval",
        )?
        .ok_or("retry_back_off needs a base_interval")?
    } else {
        Duration::from_millis(25)
    };
    let max = positive(backoff.max_interval_opt().as_deref(), "retry max_interval")?
        .unwrap_or_else(|| base.saturating_mul(10));
    Ok(Some(RetrySettings {
        codes,
        retries,
        base,
        max,
    }))
}

pub(super) fn parse_header_matcher(
    rule: &route_pb::HeaderMatcher,
) -> Result<HeaderMatcher, Invalid> {
    let name = text(rule.name()).to_ascii_lowercase();
    if name.is_empty() {
        return Err("header matcher has no name".to_owned());
    }
    let plain = |pattern: TextPattern| {
        HeaderValueMatcher::Text(TextMatcher {
            pattern,
            ignore_case: false,
        })
    };
    let value = if rule.has_exact_match() {
        plain(TextPattern::Exact(text(rule.exact_match())))
    } else if rule.has_prefix_match() {
        plain(TextPattern::Prefix(text(rule.prefix_match())))
    } else if rule.has_suffix_match() {
        plain(TextPattern::Suffix(text(rule.suffix_match())))
    } else if rule.has_contains_match() {
        plain(TextPattern::Contains(text(rule.contains_match())))
    } else if rule.has_string_match() {
        HeaderValueMatcher::Text(parse_text_matcher(&rule.string_match())?)
    } else if rule.has_range_match() {
        HeaderValueMatcher::Range {
            start: rule.range_match().start(),
            end: rule.range_match().end(),
        }
    } else if rule.has_safe_regex_match() {
        plain(TextPattern::Regex(Pattern::new(text(
            rule.safe_regex_match().regex(),
        ))?))
    } else {
        // Envoy treats a matcher with no value rule as a presence check.
        HeaderValueMatcher::Present(!rule.has_present_match() || rule.present_match())
    };
    Ok(HeaderMatcher {
        name,
        value,
        invert: rule.invert_match(),
    })
}

pub(super) fn parse_text_matcher(rule: &matcher_pb::StringMatcher) -> Result<TextMatcher, Invalid> {
    // `ignore_case` does not apply to a regex, which has its own flag for it.
    let ignore_case = rule.ignore_case() && !rule.has_safe_regex();
    let fold = |value: &ProtoStr| {
        let value = text(value);
        if ignore_case {
            value.to_ascii_lowercase()
        } else {
            value
        }
    };
    let pattern = if rule.has_exact() {
        TextPattern::Exact(fold(rule.exact()))
    } else if rule.has_prefix() {
        TextPattern::Prefix(fold(rule.prefix()))
    } else if rule.has_suffix() {
        TextPattern::Suffix(fold(rule.suffix()))
    } else if rule.has_contains() {
        TextPattern::Contains(fold(rule.contains()))
    } else if rule.has_safe_regex() {
        TextPattern::Regex(Pattern::new(text(rule.safe_regex().regex()))?)
    } else {
        return Err("string matcher has no supported pattern".to_owned());
    };
    Ok(TextMatcher {
        pattern,
        ignore_case,
    })
}

// Clusters.

fn parse_cluster(cluster: &cluster_pb::Cluster) -> Result<Cluster, Invalid> {
    if !cluster.transport_socket_matches().is_empty() {
        return Err("transport_socket_matches is not supported".to_owned());
    }
    if cluster.has_lrs_server() && !cluster.lrs_server().has_self() {
        return Err("lrs_server must be self".to_owned());
    }
    let discovery = if cluster.has_cluster_type() {
        let custom = cluster.cluster_type();
        if custom.name().as_bytes() != b"envoy.clusters.aggregate" {
            return Err(format!(
                "unsupported cluster type {:?}",
                text(custom.name())
            ));
        }
        let config: aggregate_pb::ClusterConfig =
            decode(&custom.typed_config(), "aggregate cluster")?;
        let names: Vec<_> = config.clusters().into_iter().map(text).collect();
        if names.is_empty() {
            return Err("aggregate cluster lists no clusters".to_owned());
        }
        Discovery::Aggregate(names)
    } else {
        match cluster.r#type() {
            cluster_pb::cluster::DiscoveryType::Eds => {
                let eds = cluster.eds_cluster_config();
                if !from_this_server(&eds.eds_config()) {
                    return Err("eds_config must be ads or self".to_owned());
                }
                let service = Some(text(eds.service_name())).filter(|name| !name.is_empty());
                if service.is_none() && cluster.name().as_bytes().starts_with(b"xdstp:") {
                    return Err("an xdstp cluster needs an EDS service_name".to_owned());
                }
                Discovery::Endpoints(service)
            }
            cluster_pb::cluster::DiscoveryType::LogicalDns => {
                Discovery::Dns(dns_target(&cluster.load_assignment())?)
            }
            other => return Err(format!("unsupported cluster discovery type {}", other.0)),
        }
    };
    let security = if !cluster.has_transport_socket() {
        None
    } else {
        // An error here also keeps plaintext away from a cluster that asks
        // for something else.
        let host = match &discovery {
            Discovery::Endpoints(_) => None,
            Discovery::Dns(target) => target.rsplit_once(':').map(|(host, _)| host),
            Discovery::Aggregate(_) => {
                return Err("transport_socket does not apply to an aggregate cluster".to_owned());
            }
        };
        Some(Arc::new(security::parse(
            &cluster.transport_socket(),
            host,
        )?))
    };
    let (lb_policy, by_locality) = if cluster.has_load_balancing_policy() {
        convert_policy(&cluster.load_balancing_policy(), 0)?
    } else {
        legacy_policy(cluster)?
    };
    check_policy(&lb_policy)?;
    let outlier = cluster
        .outlier_detection_opt()
        .as_deref()
        .map(parse_outlier)
        .transpose()?;
    let breakers = cluster.circuit_breakers();
    let max_connections = breakers
        .per_host_thresholds()
        .into_iter()
        .find(|limit| limit.priority() == core_pb::RoutingPriority::Default)
        .and_then(|limit| limit.max_connections_opt().map(|limit| limit.value()));
    if max_connections == Some(0) {
        return Err("per_host_thresholds.max_connections must be at least 1".to_owned());
    }
    let max_requests = breakers
        .thresholds()
        .into_iter()
        .find(|limit| limit.priority() == core_pb::RoutingPriority::Default)
        .and_then(|limit| limit.max_requests_opt().map(|limit| limit.value()))
        .unwrap_or(1024);
    if cluster.has_lrs_server() && !cluster.lrs_server().has_self() {
        return Err("lrs_server must be self".to_owned());
    }
    Ok(Cluster {
        discovery,
        lb_policy,
        by_locality,
        outlier,
        max_requests,
        max_connections,
        security,
        report_load: cluster.has_lrs_server(),
        load_metrics: MetricFilter::new(
            cluster.lrs_report_endpoint_metrics().into_iter().map(text),
        ),
        session_hosts: parse_session_hosts(cluster),
    })
}

fn parse_session_hosts(cluster: &cluster_pb::Cluster) -> SessionHosts {
    let config = cluster.common_lb_config();
    if !config.has_override_host_status() {
        return SessionHosts::default();
    }
    // Other states never keep a session (A55).
    let mut hosts = SessionHosts {
        unknown: false,
        healthy: false,
        draining: false,
    };
    for status in config.override_host_status().statuses() {
        match status {
            core_pb::HealthStatus::Unknown => hosts.unknown = true,
            core_pb::HealthStatus::Healthy => hosts.healthy = true,
            core_pb::HealthStatus::Draining => hosts.draining = true,
            _ => {}
        }
    }
    hosts
}

fn dns_target(assignment: &endpoint_pb::ClusterLoadAssignment) -> Result<String, Invalid> {
    let bad = || "a LOGICAL_DNS cluster needs exactly one endpoint with a host and port".to_owned();
    let mut localities = assignment.endpoints().into_iter();
    let (Some(locality), None) = (localities.next(), localities.next()) else {
        return Err(bad());
    };
    let mut endpoints = locality.lb_endpoints().into_iter();
    let (Some(endpoint), None) = (endpoints.next(), endpoints.next()) else {
        return Err(bad());
    };
    let address = endpoint.endpoint().address().socket_address();
    if address.address().as_bytes().is_empty() || address.port_value() == 0 {
        return Err(bad());
    }
    host_port(&address)
}

fn host_port(address: &core_pb::SocketAddress) -> Result<String, Invalid> {
    let host = text(address.address());
    let port = u16::try_from(address.port_value())
        .map_err(|_| format!("port {} is out of range", address.port_value()))?;
    Ok(if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    })
}

fn ring_hash(xx_hash: bool, min: Option<u64>, max: Option<u64>) -> Result<Value, Invalid> {
    if !xx_hash {
        return Err("ring_hash supports only XX_HASH".to_owned());
    }
    let max = max.unwrap_or(8 << 20);
    let min = min.unwrap_or(1024);
    if max > 8 << 20 || min > max {
        return Err("ring_hash needs minimum <= maximum <= 8388608 entries".to_owned());
    }
    // A42 lets clients cap the ring to bound memory. 4096 is its default.
    Ok(json!([{"ring_hash_experimental": {
        "minRingSize": min.clamp(1, 4096), "maxRingSize": max.clamp(1, 4096),
    }}]))
}

/// The `lb_policy` enum that predates A52, and whether localities split first.
fn legacy_policy(cluster: &cluster_pb::Cluster) -> Result<(Value, bool), Invalid> {
    match cluster.lb_policy() {
        cluster_pb::cluster::LbPolicy::RoundRobin => Ok((json!([{"round_robin": {}}]), true)),
        cluster_pb::cluster::LbPolicy::RingHash => {
            let config = cluster.ring_hash_lb_config();
            ring_hash(
                config.hash_function()
                    == cluster_pb::cluster::ring_hash_lb_config::HashFunction::XxHash,
                config.minimum_ring_size_opt().map(|size| size.value()),
                config.maximum_ring_size_opt().map(|size| size.value()),
            )
            .map(|policy| (policy, false))
        }
        cluster_pb::cluster::LbPolicy::LeastRequest => {
            let choices = cluster
                .least_request_lb_config()
                .choice_count_opt()
                .map_or(2, |count| count.value());
            Ok((
                json!([{"least_request_experimental": {"choiceCount": choices}}]),
                true,
            ))
        }
        other => Err(format!("unsupported lb_policy {}", other.0)),
    }
}

/// A52: the first policy in the list that this client implements, and whether
/// localities split first.
fn convert_policy(
    policy: &cluster_pb::LoadBalancingPolicy,
    depth: usize,
) -> Result<(Value, bool), Invalid> {
    if depth >= 16 {
        return Err("load_balancing_policy nests deeper than 16 levels".to_owned());
    }
    for entry in policy.policies() {
        let any = entry.typed_extension_config().typed_config();
        let url = text(any.type_url());
        let name = url.rsplit('/').next().unwrap_or_default();
        let converted = match name {
            "envoy.extensions.load_balancing_policies.round_robin.v3.RoundRobin" => {
                json!([{"round_robin": {}}])
            }
            "envoy.extensions.load_balancing_policies.wrr_locality.v3.WrrLocality" => {
                let config: lb_pb::wrr_locality::v3::WrrLocality = decode(&any, name)?;
                let (child, _) = convert_policy(&config.endpoint_picking_policy(), depth + 1)?;
                return Ok((child, true));
            }
            "envoy.extensions.load_balancing_policies.least_request.v3.LeastRequest" => {
                let config: lb_pb::least_request::v3::LeastRequest = decode(&any, name)?;
                let choices = config.choice_count_opt().map_or(2, |count| count.value());
                json!([{"least_request_experimental": {"choiceCount": choices}}])
            }
            "envoy.extensions.load_balancing_policies.ring_hash.v3.RingHash" => {
                use lb_pb::ring_hash::v3::{RingHash, ring_hash::HashFunction};
                let config: RingHash = decode(&any, name)?;
                ring_hash(
                    matches!(
                        config.hash_function(),
                        HashFunction::XxHash | HashFunction::DefaultHash
                    ),
                    config.minimum_ring_size_opt().map(|size| size.value()),
                    config.maximum_ring_size_opt().map(|size| size.value()),
                )?
            }
            "envoy.extensions.load_balancing_policies.pick_first.v3.PickFirst" => {
                let config: lb_pb::pick_first::v3::PickFirst = decode(&any, name)?;
                json!([{"pick_first": {"shuffleAddressList": config.shuffle_address_list()}}])
            }
            "envoy.extensions.load_balancing_policies.client_side_weighted_round_robin.v3.ClientSideWeightedRoundRobin" => {
                weighted_round_robin(&decode(&any, name)?)?
            }
            "xds.type.v3.TypedStruct" => {
                let config: xds::r#type::v3::TypedStruct = decode(&any, name)?;
                match custom_policy(config.type_url(), &config.value())? {
                    Some(policy) => policy,
                    None => continue,
                }
            }
            "udpa.type.v1.TypedStruct" => {
                let config: udpa::r#type::v1::TypedStruct = decode(&any, name)?;
                match custom_policy(config.type_url(), &config.value())? {
                    Some(policy) => policy,
                    None => continue,
                }
            }
            _ => continue,
        };
        return Ok((converted, false));
    }
    Err("load_balancing_policy lists no supported policy".to_owned())
}

/// A registered gRPC policy named by the last part of the type URL.
fn custom_policy(url: &ProtoStr, config: &wkt::Struct) -> Result<Option<Value>, Invalid> {
    let url = text(url);
    let name = match url.rsplit('/').next().unwrap_or_default() {
        "ring_hash_experimental" => "ring_hash",
        "least_request_experimental" => "least_request",
        name => name,
    };
    crate::lb::ensure_default_policies_registered();
    if !crate::lb::is_policy_registered(name) {
        return Ok(None);
    }
    let config = config
        .to_json()
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|error| error.to_string()))
        .map_err(|error| format!("policy {name:?} has bad settings: {error}"))?;
    Ok(Some(json!([{name: config}])))
}

fn seconds(value: Duration) -> String {
    format!("{}.{:09}s", value.as_secs(), value.subsec_nanos())
}

fn weighted_round_robin(
    config: &lb_pb::client_side_weighted_round_robin::v3::ClientSideWeightedRoundRobin,
) -> Result<Value, Invalid> {
    let mut out = serde_json::Map::new();
    if let Some(value) = config.enable_oob_load_report_opt() {
        out.insert("enableOobLoadReport".into(), value.value().into());
    }
    for (name, value) in [
        ("oobReportingPeriod", config.oob_reporting_period_opt()),
        ("blackoutPeriod", config.blackout_period_opt()),
        (
            "weightExpirationPeriod",
            config.weight_expiration_period_opt(),
        ),
        ("weightUpdatePeriod", config.weight_update_period_opt()),
    ] {
        if let Some(value) = value {
            out.insert(name.into(), seconds(duration(&value, name)?).into());
        }
    }
    if let Some(value) = config.error_utilization_penalty_opt() {
        out.insert(
            "errorUtilizationPenalty".into(),
            f64::from(value.value()).into(),
        );
    }
    let metrics: Vec<Value> = config
        .metric_names_for_computing_utilization()
        .into_iter()
        .map(|name| text(name).into())
        .collect();
    if !metrics.is_empty() {
        out.insert("metricNamesForComputingUtilization".into(), metrics.into());
    }
    Ok(json!([{"weighted_round_robin": out}]))
}

/// Run the policy through the service config parser and registry (A52).
fn check_policy(policy: &Value) -> Result<(), Invalid> {
    let config = ServiceConfig::parse_value(&json!({"loadBalancingConfig": policy}))
        .map_err(|status| format!("invalid load balancing policy: {}", status.message()))?;
    crate::lb::ensure_default_policies_registered();
    if crate::lb::first_registered_policy(config.lb_policies()).is_none() {
        return Err("load balancing policy is not implemented by this client".to_owned());
    }
    Ok(())
}

/// Whether the policy, at any depth, picks by request hash.
pub(super) fn hashes_requests(policy: &Value) -> bool {
    ServiceConfig::parse_value(&json!({"loadBalancingConfig": policy})).is_ok_and(|config| {
        config
            .lb_policies()
            .iter()
            .any(LbPolicyConfig::uses_request_hash)
    })
}

fn parse_outlier(config: &cluster_pb::OutlierDetection) -> Result<Value, Invalid> {
    let mut out = serde_json::Map::new();
    for (name, value) in [
        ("interval", config.interval_opt()),
        ("baseEjectionTime", config.base_ejection_time_opt()),
        ("maxEjectionTime", config.max_ejection_time_opt()),
    ] {
        if let Some(value) = value {
            out.insert(name.into(), seconds(duration(&value, name)?).into());
        }
    }
    let percent = |value: Option<&wkt::UInt32Value>, name: &str| match value.map(|v| v.value()) {
        Some(value) if value > 100 => Err(format!("outlier_detection.{name} exceeds 100")),
        value => Ok(value),
    };
    if let Some(value) = percent(
        config.max_ejection_percent_opt().as_deref(),
        "max_ejection_percent",
    )? {
        out.insert("maxEjectionPercent".into(), value.into());
    }
    let success = percent(
        config.enforcing_success_rate_opt().as_deref(),
        "enforcing_success_rate",
    )?;
    let failure = percent(
        config.enforcing_failure_percentage_opt().as_deref(),
        "enforcing_failure_percentage",
    )?;
    let threshold = percent(
        config.failure_percentage_threshold_opt().as_deref(),
        "failure_percentage_threshold",
    )?;
    let object = |fields: [(&str, Option<u32>); 4]| {
        Value::Object(
            fields
                .into_iter()
                .filter_map(|(name, value)| Some((name.to_owned(), value?.into())))
                .collect(),
        )
    };
    if success != Some(0) {
        out.insert(
            "successRateEjection".into(),
            object([
                (
                    "stdevFactor",
                    config.success_rate_stdev_factor_opt().map(|v| v.value()),
                ),
                ("enforcementPercentage", success),
                (
                    "minimumHosts",
                    config.success_rate_minimum_hosts_opt().map(|v| v.value()),
                ),
                (
                    "requestVolume",
                    config.success_rate_request_volume_opt().map(|v| v.value()),
                ),
            ]),
        );
    }
    if failure.is_some_and(|percent| percent > 0) {
        out.insert(
            "failurePercentageEjection".into(),
            object([
                ("threshold", threshold),
                ("enforcementPercentage", failure),
                (
                    "minimumHosts",
                    config
                        .failure_percentage_minimum_hosts_opt()
                        .map(|v| v.value()),
                ),
                (
                    "requestVolume",
                    config
                        .failure_percentage_request_volume_opt()
                        .map(|v| v.value()),
                ),
            ]),
        );
    }
    Ok(Value::Object(out))
}

// Endpoints.

fn hash_key(metadata: &core_pb::Metadata) -> Option<Arc<str>> {
    static IGNORED: OnceLock<bool> = OnceLock::new();
    // A76 lets a deployment keep the ring it had before keys were read.
    let ignored = *IGNORED.get_or_init(|| {
        std::env::var("GRPC_XDS_ENDPOINT_HASH_KEY_BACKWARD_COMPAT")
            .is_ok_and(|value| value.eq_ignore_ascii_case("true"))
    });
    if ignored {
        return None;
    }
    let fields = metadata.filter_metadata().get("envoy.lb")?;
    let key = fields.fields().get("hash_key")?;
    let key = text(key.string_value());
    (!key.is_empty()).then(|| key.into())
}

fn parse_endpoints(assignment: &endpoint_pb::ClusterLoadAssignment) -> Result<Endpoints, Invalid> {
    let mut drops = Vec::new();
    for drop in assignment.policy().drop_overloads() {
        drops.push((text(drop.category()), per_million(&drop.drop_percentage())?));
    }
    let mut levels: BTreeMap<u32, HashMap<Arc<str>, Locality>> = BTreeMap::new();
    let mut order: Vec<(u32, Arc<str>)> = Vec::new();
    let mut addresses = HashSet::new();
    for group in assignment.endpoints() {
        if !group.has_locality() {
            return Err("endpoints have no locality".to_owned());
        }
        let weight = group.load_balancing_weight().value();
        if weight == 0 {
            continue;
        }
        let id = group.locality();
        let id = LocalityId {
            region: text(id.region()),
            zone: text(id.zone()),
            sub_zone: text(id.sub_zone()),
        };
        let name: Arc<str> = format!(
            "{{region={:?}, zone={:?}, sub_zone={:?}}}",
            id.region, id.zone, id.sub_zone
        )
        .into();
        let mut endpoints = Vec::new();
        let mut total = 0u32;
        for endpoint in group.lb_endpoints() {
            let weight = endpoint
                .load_balancing_weight_opt()
                .map_or(1, |weight| weight.value());
            if weight == 0 {
                return Err("endpoint has weight zero".to_owned());
            }
            total = total
                .checked_add(weight)
                .ok_or("total weight of endpoints exceeds the uint32 range")?;
            let mut parse = |address: &core_pb::Address| {
                if !address.has_socket_address() {
                    return Err("endpoint has no socket_address".to_owned());
                }
                let address = host_port(&address.socket_address())?;
                let address: SocketAddr = address
                    .parse()
                    .map_err(|_| format!("endpoint address {address} is not an IP address"))?;
                if !addresses.insert(address) {
                    return Err(format!("duplicate endpoint address {address}"));
                }
                Ok(address)
            };
            let host = endpoint.endpoint();
            let address = parse(&host.address())?;
            let mut alternates = Vec::new();
            for other in host.additional_addresses() {
                alternates.push(parse(&other.address())?);
            }
            let health = match endpoint.health_status() {
                core_pb::HealthStatus::Unknown => Health::Unknown,
                core_pb::HealthStatus::Healthy => Health::Healthy,
                core_pb::HealthStatus::Draining => Health::Draining,
                // Other states must not take traffic (A27).
                _ => continue,
            };
            endpoints.push(Endpoint {
                address,
                alternates,
                weight,
                health,
                hash_key: hash_key(&endpoint.metadata()),
                // A name that cannot be an authority is the same as none.
                hostname: host
                    .hostname()
                    .to_str()
                    .ok()
                    .and_then(|name| name.parse().ok()),
            });
        }
        let priority = group.priority();
        let level = levels.entry(priority).or_default();
        let locality = Locality {
            name: Arc::clone(&name),
            id,
            weight,
            endpoints,
        };
        if level.insert(Arc::clone(&name), locality).is_some() {
            return Err(format!("duplicate locality {name} in priority {priority}"));
        }
        order.push((priority, name));
    }
    let mut priorities = Vec::with_capacity(levels.len());
    for (expected, (priority, mut level)) in levels.into_iter().enumerate() {
        if usize::try_from(priority) != Ok(expected) {
            return Err(format!("priority {expected} is missing"));
        }
        level
            .values()
            .try_fold(0u32, |sum, locality| sum.checked_add(locality.weight))
            .ok_or("total weight of localities exceeds the uint32 range")?;
        priorities.push(
            order
                .iter()
                .filter(|(level, _)| *level == priority)
                .filter_map(|(_, name)| level.remove(name))
                .collect(),
        );
    }
    Ok(Endpoints { priorities, drops })
}
