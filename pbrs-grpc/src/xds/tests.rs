//! End-to-end tests against an in-process control plane and real servers.

use super::XdsBootstrap;
use super::proto::envoy::config::cluster::v3 as cluster_pb;
use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::config::endpoint::v3 as endpoint_pb;
use super::proto::envoy::config::listener::v3 as listener_pb;
use super::proto::envoy::config::route::v3 as route_pb;
use super::proto::envoy::extensions::clusters::aggregate::v3 as aggregate_pb;
use super::proto::envoy::extensions::filters::common::fault::v3 as delay_pb;
use super::proto::envoy::extensions::filters::http::fault::v3 as fault_pb;
use super::proto::envoy::extensions::filters::http::router::v3 as router_pb;
use super::proto::envoy::extensions::filters::network::http_connection_manager::v3 as hcm_pb;
use super::proto::envoy::service::discovery::v3 as discovery_pb;
use super::proto::envoy::r#type::matcher::v3 as matcher_pb;
use super::proto::envoy::r#type::v3 as type_pb;
use super::resource::Kind;
use crate::resolver::ResolverConfig;
use crate::{
    Channel, Code, Greeter, GreeterServer, HelloReply, HelloRequest, Request, Response, Router,
    Status, Streaming,
};
use discovery_pb::{
    AggregatedDiscoveryService, AggregatedDiscoveryServiceServer, DiscoveryRequest,
    DiscoveryResponse,
};
use pbrs::wkt::{Any, Duration as ProtoDuration, UInt32Value, UInt64Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;

const UNARY: &str = "/helloworld.Greeter/SayHello";
const SERVER: &str = "/helloworld.Greeter/ServerHello";
const CLIENT: &str = "/helloworld.Greeter/ClientHello";
const BIDI: &str = "/helloworld.Greeter/StreamHello";

struct Abort(JoinHandle<()>);

impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// Backends.

/// Answers with its own name, after failing the first `fail` requests.
struct Backend {
    tag: &'static str,
    calls: Arc<AtomicUsize>,
    /// What the last unary request asked for.
    authority: Arc<Mutex<String>>,
    fail: AtomicU32,
    delay: Duration,
}

struct Running {
    address: SocketAddr,
    calls: Arc<AtomicUsize>,
    authority: Arc<Mutex<String>>,
    _task: Abort,
}

fn reply(text: &str) -> HelloReply {
    let mut reply = HelloReply::new();
    reply.set_message(text);
    reply
}

impl Backend {
    async fn begin(&self) -> Result<(), Status> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.delay).await;
        let fails = self
            .fail
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            });
        match fails {
            Ok(_) => Err(Status::unavailable("try again")),
            Err(_) => Ok(()),
        }
    }
}

impl Greeter for Backend {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let authority = request.authority().unwrap_or_default().to_owned();
        *self.authority.lock().await = authority;
        self.begin().await?;
        let mut load = crate::orca::OrcaLoadReport::new();
        load.set_cpu_utilization(0.5);
        load.named_metrics_mut().insert("queue", 2.0);
        load.named_metrics_mut().insert("other", 3.0);
        let mut response = Response::new(reply(self.tag));
        response
            .trailers_mut()
            .insert_bin(crate::orca::TRAILER, crate::orca::encode_trailer(&load)?)?;
        Ok(response)
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        self.begin().await?;
        let (tx, stream) = Streaming::channel(1);
        tx.send(reply(self.tag)).await?;
        Ok(Response::new(stream))
    }

    async fn client_hello(
        &self,
        mut request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        self.begin().await?;
        let mut text = self.tag.to_string();
        while let Some(message) = request.get_mut().message().await? {
            text.push_str(&message.name().to_string());
        }
        Ok(Response::new(reply(&text)))
    }

    async fn stream_hello(
        &self,
        mut request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        self.begin().await?;
        let (tx, stream) = Streaming::channel(1);
        let tag = self.tag;
        tokio::spawn(async move {
            while let Ok(Some(_)) = request.get_mut().message().await {
                if tx.send(reply(tag)).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

async fn backend_with(tag: &'static str, fail: u32, delay: Duration) -> Running {
    let calls = Arc::new(AtomicUsize::new(0));
    let authority = Arc::default();
    let service = Backend {
        tag,
        authority: Arc::clone(&authority),
        calls: Arc::clone(&calls),
        fail: AtomicU32::new(fail),
        delay,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        let router = Router::new().add_service(GreeterServer::new(service));
        router.serve_listener(listener).await.ok();
    });
    Running {
        address,
        calls,
        authority,
        _task: Abort(task),
    }
}

async fn backend(tag: &'static str) -> Running {
    backend_with(tag, 0, Duration::ZERO).await
}

// Control plane.

type World = BTreeMap<Kind, BTreeMap<String, Any>>;

/// What the client reported about one response.
#[derive(Clone, Debug)]
struct Verdict {
    kind: Kind,
    error: Option<String>,
}

#[derive(Clone)]
struct Control {
    world: watch::Sender<(u64, World)>,
    verdicts: Arc<Mutex<Vec<Verdict>>>,
    nodes: Arc<Mutex<Vec<String>>>,
    reports: lrs::Reports,
}

struct ControlPlane {
    address: SocketAddr,
    control: Control,
    _task: Abort,
}

impl AggregatedDiscoveryService for Control {
    async fn stream_aggregated_resources(
        &self,
        mut request: Request<Streaming<DiscoveryRequest>>,
    ) -> Result<Response<Streaming<DiscoveryResponse>>, Status> {
        let (tx, stream) = Streaming::channel(16);
        let this = self.clone();
        tokio::spawn(async move {
            let mut world = this.world.subscribe();
            let mut names: HashMap<Kind, BTreeSet<String>> = HashMap::new();
            let mut nonce = 0u64;
            loop {
                let kinds: Vec<Kind> = tokio::select! {
                    message = request.get_mut().message() => {
                        let Ok(Some(message)) = message else { return };
                        let url = message.type_url().to_str().expect("url").to_owned();
                        let kind = Kind::from_type_url(&url).expect("known type");
                        if message.has_node() {
                            let id = message.node().id().to_str().expect("id").to_owned();
                            this.nodes.lock().await.push(id);
                        }
                        if !message.response_nonce().as_bytes().is_empty() {
                            this.verdicts.lock().await.push(Verdict {
                                kind,
                                error: message
                                    .has_error_detail()
                                    .then(|| message.error_detail().message().to_string()),
                            });
                        }
                        let wanted: BTreeSet<String> = message
                            .resource_names()
                            .into_iter()
                            .map(|name| name.to_str().expect("name").to_owned())
                            .collect();
                        if names.get(&kind) == Some(&wanted) {
                            continue;
                        }
                        names.insert(kind, wanted);
                        vec![kind]
                    }
                    changed = world.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        Kind::ALL.to_vec()
                    }
                };
                let (version, snapshot) = world.borrow_and_update().clone();
                for kind in kinds {
                    let Some(wanted) = names.get(&kind).filter(|names| !names.is_empty()) else {
                        continue;
                    };
                    nonce += 1;
                    let mut response = DiscoveryResponse::new();
                    response.set_type_url(kind.type_url());
                    response.set_version_info(version.to_string());
                    response.set_nonce(nonce.to_string());
                    for (name, any) in snapshot.get(&kind).into_iter().flatten() {
                        if wanted.contains(name) {
                            response.resources_mut().push(any.clone());
                        }
                    }
                    if tx.send(response).await.is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Response::new(stream))
    }
}

impl ControlPlane {
    async fn start() -> Self {
        Self::on(TcpListener::bind("127.0.0.1:0").await.expect("bind"))
    }

    fn on(listener: TcpListener) -> Self {
        let control = Control {
            world: watch::channel((1, World::new())).0,
            verdicts: Arc::default(),
            nodes: Arc::default(),
            reports: lrs::Reports::default(),
        };
        let address = listener.local_addr().expect("address");
        let service = control.clone();
        let task = tokio::spawn(async move {
            Router::new()
                .add_service(lrs::service(&service.reports))
                .add_service(AggregatedDiscoveryServiceServer::new(service))
                .serve_listener(listener)
                .await
                .ok();
        });
        Self {
            address,
            control,
            _task: Abort(task),
        }
    }

    fn set(&self, resources: impl IntoIterator<Item = Item>) {
        self.control.world.send_modify(|(version, world)| {
            *version += 1;
            for (kind, name, any) in resources {
                world.entry(kind).or_default().insert(name, any);
            }
        });
    }

    fn remove(&self, kind: Kind, name: &str) {
        self.control.world.send_modify(|(version, world)| {
            *version += 1;
            world.entry(kind).or_default().remove(name);
        });
    }

    /// The text of the first rejection of `kind`.
    async fn rejection(&self, kind: Kind) -> String {
        eventually(async || {
            self.control
                .verdicts
                .lock()
                .await
                .iter()
                .find_map(|verdict| verdict.error.clone().filter(|_| verdict.kind == kind))
        })
        .await
    }
}

async fn eventually<T>(mut probe: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = probe().await {
            return value;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition was not met in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// Resources.

type Item = (Kind, String, Any);

fn any(name: &str, message: &impl pbrs::Serialize) -> Any {
    let mut any = Any::new();
    any.set_type_url(format!("type.googleapis.com/{name}"));
    any.set_value(message.serialize().expect("serialize"));
    any
}

fn item(kind: Kind, name: &str, message: &impl pbrs::Serialize) -> Item {
    let url = kind.type_url().rsplit('/').next().expect("name");
    (kind, name.to_owned(), any(url, message))
}

fn ads() -> core_pb::ConfigSource {
    let mut source = core_pb::ConfigSource::new();
    source.set_ads(core_pb::AggregatedConfigSource::new());
    source
}

fn manager() -> hcm_pb::HttpConnectionManager {
    let mut hcm = hcm_pb::HttpConnectionManager::new();
    let mut rds = hcm_pb::Rds::new();
    rds.set_config_source(ads());
    rds.set_route_config_name("routes");
    hcm.set_rds(rds);
    hcm
}

fn filter(name: &str, url: &str, config: &impl pbrs::Serialize) -> hcm_pb::HttpFilter {
    let mut filter = hcm_pb::HttpFilter::new();
    filter.set_name(name);
    filter.set_typed_config(any(url, config));
    filter
}

/// Adds the router and wraps the connection manager.
fn listener(name: &str, mut hcm: hcm_pb::HttpConnectionManager) -> Item {
    hcm.http_filters_mut().push(filter(
        "router",
        "envoy.extensions.filters.http.router.v3.Router",
        &router_pb::Router::new(),
    ));
    let mut api = listener_pb::ApiListener::new();
    api.set_api_listener(any(
        "envoy.extensions.filters.network.http_connection_manager.v3.HttpConnectionManager",
        &hcm,
    ));
    let mut listener = listener_pb::Listener::new();
    listener.set_name(name);
    listener.set_api_listener(api);
    item(Kind::Listener, name, &listener)
}

fn to_cluster(name: &str) -> route_pb::RouteAction {
    let mut action = route_pb::RouteAction::new();
    action.set_cluster(name);
    action
}

fn route(prefix: &str, action: route_pb::RouteAction) -> route_pb::Route {
    let mut rule = route_pb::RouteMatch::new();
    rule.set_prefix(prefix);
    let mut route = route_pb::Route::new();
    route.set_match(rule);
    route.set_route(action);
    route
}

fn routes(list: impl IntoIterator<Item = route_pb::Route>) -> Item {
    let mut host = route_pb::VirtualHost::new();
    host.set_name("host");
    host.domains_mut().push("*");
    for route in list {
        host.routes_mut().push(route);
    }
    let mut config = route_pb::RouteConfiguration::new();
    config.set_name("routes");
    config.virtual_hosts_mut().push(host);
    item(Kind::Route, "routes", &config)
}

fn eds_cluster(name: &str) -> cluster_pb::Cluster {
    let mut eds = cluster_pb::cluster::EdsClusterConfig::new();
    eds.set_eds_config(ads());
    let mut cluster = cluster_pb::Cluster::new();
    cluster.set_name(name);
    cluster.set_type(cluster_pb::cluster::DiscoveryType::Eds);
    cluster.set_eds_cluster_config(eds);
    cluster
}

fn cluster(name: &str) -> Item {
    item(Kind::Cluster, name, &eds_cluster(name))
}

fn u32_value(value: u32) -> UInt32Value {
    let mut out = UInt32Value::new();
    out.set_value(value);
    out
}

fn proto_duration(value: Duration) -> ProtoDuration {
    let mut out = ProtoDuration::new();
    out.set_seconds(i64::try_from(value.as_secs()).expect("seconds"));
    out.set_nanos(i32::try_from(value.subsec_nanos()).expect("nanos"));
    out
}

fn socket_address(address: SocketAddr) -> core_pb::Address {
    let mut socket = core_pb::SocketAddress::new();
    socket.set_address(address.ip().to_string());
    socket.set_port_value(u32::from(address.port()));
    let mut out = core_pb::Address::new();
    out.set_socket_address(socket);
    out
}

/// One locality per `(priority, zone, weight, addresses)`.
fn assignment(
    name: &str,
    localities: &[(u32, &str, u32, &[SocketAddr])],
) -> endpoint_pb::ClusterLoadAssignment {
    let mut out = endpoint_pb::ClusterLoadAssignment::new();
    out.set_cluster_name(name);
    for (priority, zone, weight, addresses) in localities {
        let mut id = core_pb::Locality::new();
        id.set_zone(*zone);
        let mut group = endpoint_pb::LocalityLbEndpoints::new();
        group.set_locality(id);
        group.set_priority(*priority);
        group.set_load_balancing_weight(u32_value(*weight));
        for address in *addresses {
            let mut endpoint = endpoint_pb::Endpoint::new();
            endpoint.set_address(socket_address(*address));
            let mut entry = endpoint_pb::LbEndpoint::new();
            entry.set_endpoint(endpoint);
            group.lb_endpoints_mut().push(entry);
        }
        out.endpoints_mut().push(group);
    }
    out
}

fn endpoints(name: &str, addresses: &[SocketAddr]) -> Item {
    let assignment = assignment(name, &[(0, "a", 1, addresses)]);
    item(Kind::Endpoints, name, &assignment)
}

fn percent(value: u32) -> type_pb::FractionalPercent {
    let mut out = type_pb::FractionalPercent::new();
    out.set_numerator(value);
    out
}

// Client.

fn bootstrap(servers: &[SocketAddr]) -> ResolverConfig {
    bootstrap_with(servers, &[])
}

fn bootstrap_with(servers: &[SocketAddr], features: &[&str]) -> ResolverConfig {
    let servers: Vec<_> = servers
        .iter()
        .map(|address| {
            serde_json::json!({
                "server_uri": address.to_string(),
                "channel_creds": [{"type": "insecure"}],
                "server_features": features,
            })
        })
        .collect();
    let json = serde_json::json!({"xds_servers": servers, "node": {"id": "test-node"}});
    ResolverConfig::static_only()
        .with_xds_bootstrap(XdsBootstrap::from_json(&json.to_string()).expect("bootstrap"))
}

async fn connect(plane: &ControlPlane) -> Channel {
    tokio::time::timeout(
        Duration::from_secs(10),
        Channel::connect_uri("xds:///svc", bootstrap(&[plane.address])),
    )
    .await
    .expect("first configuration arrives")
    .expect("connect")
}

async fn hello(channel: &Channel, request: Request<HelloRequest>) -> Result<String, Status> {
    let reply = channel.unary::<_, HelloReply>(UNARY, request);
    let reply = tokio::time::timeout(Duration::from_secs(10), reply)
        .await
        .expect("the call ends")?;
    Ok(reply.get_ref().message().to_string())
}

async fn say(channel: &Channel) -> Result<String, Status> {
    hello(channel, Request::new(HelloRequest::new())).await
}

async fn counts(channel: &Channel, calls: usize) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for _ in 0..calls {
        *counts.entry(say(channel).await.expect("call")).or_default() += 1;
    }
    counts
}

#[tokio::test]
async fn routes_every_call_type_by_path() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([
            route(UNARY, to_cluster("first")),
            route("/", to_cluster("second")),
        ]),
        cluster("first"),
        cluster("second"),
        endpoints("first", &[one.address]),
        endpoints("second", &[two.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("unary"), "one");

    let request = Request::new(HelloRequest::new());
    let mut stream = channel
        .server_streaming::<_, HelloReply>(SERVER, request)
        .await
        .expect("server streaming")
        .into_inner();
    let message = stream.message().await.expect("message").expect("some");
    assert_eq!(message.message().to_string(), "two");

    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(CLIENT, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("send");
    drop(tx);
    let reply = call.await.expect("client streaming");
    assert_eq!(reply.get_ref().message().to_string(), "two");

    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("send");
    let mut stream = call.await.expect("bidi").into_inner();
    let message = stream.message().await.expect("message").expect("some");
    assert_eq!(message.message().to_string(), "two");
    drop(tx);

    assert_eq!(*plane.control.nodes.lock().await, ["test-node"]);
    assert!(
        plane
            .control
            .verdicts
            .lock()
            .await
            .iter()
            .all(|verdict| verdict.error.is_none())
    );
}

#[tokio::test]
async fn matches_headers_and_weights() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    let mut canary = route("/", to_cluster("second"));
    let mut rule = route_pb::HeaderMatcher::new();
    rule.set_name("X-Canary");
    rule.set_exact_match("yes");
    canary.match_mut().headers_mut().push(rule);
    let mut split = route_pb::WeightedCluster::new();
    for (name, weight) in [("first", 3), ("second", 1), ("unused", 0)] {
        let mut entry = route_pb::weighted_cluster::ClusterWeight::new();
        entry.set_name(name);
        entry.set_weight(u32_value(weight));
        split.clusters_mut().push(entry);
    }
    let mut action = route_pb::RouteAction::new();
    action.set_weighted_clusters(split);
    plane.set([
        listener("svc", manager()),
        routes([canary, route("/", action)]),
        cluster("first"),
        cluster("second"),
        endpoints("first", &[one.address]),
        endpoints("second", &[two.address]),
    ]);
    let channel = connect(&plane).await;
    for _ in 0..5 {
        let mut request = Request::new(HelloRequest::new());
        request
            .metadata_mut()
            .insert("x-canary", "yes")
            .expect("header");
        assert_eq!(hello(&channel, request).await.expect("call"), "two");
    }
    let counts = counts(&channel, 400).await;
    let first = counts.get("one").copied().unwrap_or(0);
    assert!((250..350).contains(&first), "{counts:?}");
}

#[tokio::test]
async fn fails_over_between_priorities() {
    let near = backend("near").await;
    let far = backend("far").await;
    let plane = ControlPlane::start().await;
    let levels = assignment(
        "c",
        &[
            (0, "near", 1, &[near.address]),
            (1, "far", 1, &[far.address]),
        ],
    );
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        item(Kind::Endpoints, "c", &levels),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("call"), "near");
    drop(near);
    eventually(async || (say(&channel).await.ok()? == "far").then_some(())).await;
}

#[tokio::test]
async fn splits_traffic_by_locality_weight() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    let split = assignment(
        "c",
        &[(0, "a", 3, &[one.address]), (0, "b", 1, &[two.address])],
    );
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        item(Kind::Endpoints, "c", &split),
    ]);
    let channel = connect(&plane).await;
    let counts = counts(&channel, 400).await;
    let first = counts.get("one").copied().unwrap_or(0);
    assert!((250..350).contains(&first), "{counts:?}");
}

#[tokio::test]
async fn switches_clusters_without_losing_a_request() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("first"))]),
        cluster("first"),
        endpoints("first", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("call"), "one");
    // The route changes long before the new cluster can take traffic.
    plane.set([routes([route("/", to_cluster("second"))])]);
    for _ in 0..20 {
        assert_eq!(say(&channel).await.expect("call"), "one");
    }
    plane.set([cluster("second"), endpoints("second", &[two.address])]);
    eventually(async || (say(&channel).await.expect("no failed call") == "two").then_some(()))
        .await;
}

#[tokio::test]
async fn keeps_the_last_good_resource_after_a_rejection() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("call"), "one");

    let mut secure = eds_cluster("c");
    let mut socket = core_pb::TransportSocket::new();
    socket.set_name("envoy.transport_sockets.tls");
    secure.set_transport_socket(socket);
    plane.set([item(Kind::Cluster, "c", &secure)]);
    let error = plane.rejection(Kind::Cluster).await;
    assert!(error.contains("transport_socket"), "{error}");
    assert_eq!(say(&channel).await.expect("call"), "one");
}

#[tokio::test]
async fn never_sends_plaintext_to_a_cluster_that_wants_tls() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    let mut secure = eds_cluster("c");
    let mut socket = core_pb::TransportSocket::new();
    socket.set_name("envoy.transport_sockets.tls");
    secure.set_transport_socket(socket);
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        item(Kind::Cluster, "c", &secure),
        endpoints("c", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    let status = say(&channel).await.expect_err("rejected cluster");
    assert_eq!(status.code(), Code::Unavailable);
    assert!(status.message().contains("transport_socket"), "{status}");
    assert_eq!(one.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn reports_missing_and_deleted_resources() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    // The listener never shows up, so the wait has to end by itself.
    let channel = connect(&plane).await;
    let status = say(&channel).await.expect_err("no listener");
    assert_eq!(status.code(), Code::Unavailable);
    assert!(status.message().contains("does not exist"), "{status}");

    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    eventually(async || say(&channel).await.ok()).await;
    plane.remove(Kind::Listener, "svc");
    let status = eventually(async || say(&channel).await.err()).await;
    assert!(status.message().contains("does not exist"), "{status}");
}

#[tokio::test]
async fn limits_concurrent_requests_to_a_cluster() {
    let slow = backend_with("slow", 0, Duration::from_millis(400)).await;
    let plane = ControlPlane::start().await;
    let mut limited = eds_cluster("limited");
    let mut limit = cluster_pb::circuit_breakers::Thresholds::new();
    limit.set_max_requests(u32_value(2));
    let mut breakers = cluster_pb::CircuitBreakers::new();
    breakers.thresholds_mut().push(limit);
    limited.set_circuit_breakers(breakers);
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("limited"))]),
        item(Kind::Cluster, "limited", &limited),
        endpoints("limited", &[slow.address]),
    ]);
    // The limit covers every channel in the process.
    let channel = connect(&plane).await;
    let channels = [channel.clone(), connect(&plane).await];
    let calls: Vec<_> = channels
        .iter()
        .cycle()
        .take(5)
        .map(|channel| {
            let channel = channel.clone();
            tokio::spawn(async move { say(&channel).await })
        })
        .collect();
    let mut refused = 0;
    for call in calls {
        if let Err(status) = call.await.expect("join") {
            assert_eq!(status.code(), Code::Unavailable);
            refused += 1;
        }
    }
    assert_eq!(refused, 3);
    // Finished and refused requests give their places back.
    assert_eq!(say(&channel).await.expect("call"), "slow");
}

#[tokio::test]
async fn opens_as_many_connections_as_the_cluster_allows() {
    /// Answers calls in pairs.
    struct Pairs(tokio::sync::Barrier);
    impl Greeter for Pairs {
        async fn say_hello(
            &self,
            _: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            self.0.wait().await;
            Ok(Response::new(reply("pair")))
        }
    }
    let listener_socket = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener_socket.local_addr().expect("address");
    let _server = Abort(tokio::spawn(async move {
        Router::new()
            .config(crate::ServerConfig::new().max_concurrent_streams(1))
            .add_service(GreeterServer::new(Pairs(tokio::sync::Barrier::new(2))))
            .serve_listener(listener_socket)
            .await
            .ok();
    }));
    let limited = |max: u32| {
        let mut limit = cluster_pb::circuit_breakers::Thresholds::new();
        limit.set_max_connections(u32_value(max));
        let mut breakers = cluster_pb::CircuitBreakers::new();
        breakers.per_host_thresholds_mut().push(limit);
        let mut cluster = eds_cluster("c");
        cluster.set_circuit_breakers(breakers);
        item(Kind::Cluster, "c", &cluster)
    };
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        limited(2),
        endpoints("c", &[address]),
    ]);
    let channel = connect(&plane).await;
    let pair = async { tokio::join!(say(&channel), say(&channel)) };
    let (one, two) = tokio::time::timeout(Duration::from_secs(10), pair)
        .await
        .expect("a second connection");
    assert_eq!((one.expect("call"), two.expect("call")).0, "pair");

    plane.set([limited(0)]);
    let error = plane.rejection(Kind::Cluster).await;
    assert!(error.contains("max_connections"), "{error}");
}

#[tokio::test]
async fn retries_and_times_out_as_the_route_says() {
    let flaky = backend_with("flaky", 2, Duration::ZERO).await;
    let slow = backend_with("slow", 0, Duration::from_secs(5)).await;
    let plane = ControlPlane::start().await;
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable,5xx");
    retry.set_num_retries(u32_value(2));
    let mut retried = to_cluster("flaky");
    retried.set_retry_policy(retry);
    let mut limit = route_pb::route_action::MaxStreamDuration::new();
    limit.set_max_stream_duration(proto_duration(Duration::from_millis(100)));
    let mut timed = to_cluster("slow");
    timed.set_max_stream_duration(limit);
    let mut slow_route = route("/", timed);
    let mut rule = route_pb::HeaderMatcher::new();
    rule.set_name("slow");
    rule.set_present_match(true);
    slow_route.match_mut().headers_mut().push(rule);
    plane.set([
        listener("svc", manager()),
        routes([slow_route, route("/", retried)]),
        cluster("flaky"),
        cluster("slow"),
        endpoints("flaky", &[flaky.address]),
        endpoints("slow", &[slow.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("retried"), "flaky");
    assert_eq!(flaky.calls.load(Ordering::SeqCst), 3);

    let mut request = Request::new(HelloRequest::new());
    request.metadata_mut().insert("slow", "1").expect("header");
    request.set_timeout(Duration::from_secs(60));
    let start = tokio::time::Instant::now();
    let status = hello(&channel, request).await.expect_err("route limit");
    assert_eq!(status.code(), Code::DeadlineExceeded);
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn injects_faults() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    let mut abort = fault_pb::FaultAbort::new();
    abort.set_header_abort(fault_pb::fault_abort::HeaderAbort::new());
    abort.set_percentage(percent(100));
    let mut delay = delay_pb::FaultDelay::new();
    delay.set_fixed_delay(proto_duration(Duration::from_millis(200)));
    delay.set_percentage(percent(100));
    let mut fault = fault_pb::HTTPFault::new();
    fault.set_abort(abort);
    fault.set_delay(delay);
    let mut hcm = manager();
    hcm.http_filters_mut().push(filter(
        "fault",
        "envoy.extensions.filters.http.fault.v3.HTTPFault",
        &fault,
    ));
    plane.set([
        listener("svc", hcm),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    let start = tokio::time::Instant::now();
    assert_eq!(say(&channel).await.expect("delayed"), "one");
    assert!(start.elapsed() >= Duration::from_millis(200));

    let mut request = Request::new(HelloRequest::new());
    request
        .metadata_mut()
        .insert("x-envoy-fault-abort-grpc-request", "7")
        .expect("header");
    let status = hello(&channel, request).await.expect_err("aborted");
    assert_eq!(status.code(), Code::PermissionDenied);

    let mut request = Request::new(HelloRequest::new());
    request.set_timeout(Duration::from_millis(50));
    let status = hello(&channel, request).await.expect_err("too slow");
    assert_eq!(status.code(), Code::DeadlineExceeded);
    assert_eq!(one.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn drops_requests_on_overload() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    let mut overload = endpoint_pb::cluster_load_assignment::policy::DropOverload::new();
    overload.set_category("lb");
    overload.set_drop_percentage(percent(100));
    let mut policy = endpoint_pb::cluster_load_assignment::Policy::new();
    policy.drop_overloads_mut().push(overload);
    let mut dropping = assignment("c", &[(0, "a", 1, &[one.address])]);
    dropping.set_policy(policy);
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        item(Kind::Endpoints, "c", &dropping),
    ]);
    let channel = connect(&plane).await;
    let status = say(&channel).await.expect_err("dropped");
    assert_eq!(status.code(), Code::Unavailable);
    assert!(status.message().contains("\"lb\""), "{status}");
    plane.set([endpoints("c", &[one.address])]);
    eventually(async || say(&channel).await.ok()).await;
}

#[tokio::test]
async fn hashes_a_header_onto_one_backend() {
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let plane = ControlPlane::start().await;
    let mut ring = cluster_pb::cluster::RingHashLbConfig::new();
    let mut size = UInt64Value::new();
    size.set_value(512);
    ring.set_minimum_ring_size(size);
    let mut hashed = eds_cluster("c");
    hashed.set_lb_policy(cluster_pb::cluster::LbPolicy::RingHash);
    hashed.set_ring_hash_lb_config(ring);
    let mut header = route_pb::route_action::hash_policy::Header::new();
    header.set_header_name("User");
    let mut policy = route_pb::route_action::HashPolicy::new();
    policy.set_header(header);
    let mut action = to_cluster("c");
    action.hash_policy_mut().push(policy);
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        item(Kind::Cluster, "c", &hashed),
        endpoints("c", &backends.each_ref().map(|backend| backend.address)),
    ]);
    let channel = connect(&plane).await;
    let mut used = BTreeSet::new();
    for user in 0..12 {
        let mut answers = BTreeSet::new();
        for _ in 0..4 {
            let mut request = Request::new(HelloRequest::new());
            request
                .metadata_mut()
                .insert("user", format!("user-{user}"))
                .expect("header");
            answers.insert(hello(&channel, request).await.expect("call"));
        }
        assert_eq!(answers.len(), 1, "user {user} moved between backends");
        used.extend(answers);
    }
    assert!(used.len() > 1, "every user hashed to {used:?}");
    // Without the header the request still goes somewhere.
    say(&channel).await.expect("no header");
}

/// Endpoints with the fields that `edit` sets.
fn edited(
    name: &str,
    addresses: &[SocketAddr],
    edit: impl Fn(usize, &mut endpoint_pb::LbEndpoint),
) -> Item {
    let mut assignment = assignment(name, &[(0, "a", 1, addresses)]);
    let mut group = assignment.endpoints().get(0).expect("group").to_owned();
    let entries: Vec<_> = group
        .lb_endpoints()
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let mut entry = entry.to_owned();
            edit(index, &mut entry);
            entry
        })
        .collect();
    group.lb_endpoints_mut().clear();
    for entry in entries {
        group.lb_endpoints_mut().push(entry);
    }
    assignment.endpoints_mut().clear();
    assignment.endpoints_mut().push(group);
    item(Kind::Endpoints, name, &assignment)
}

#[tokio::test]
async fn an_endpoint_key_outlives_its_address() {
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let mut next = Vec::new();
    for name in ["a", "b", "c"] {
        next.push(backend(name).await);
    }
    let keyed = |backends: &[Running]| {
        let addresses: Vec<_> = backends.iter().map(|backend| backend.address).collect();
        edited("c", &addresses, |index, entry| {
            let key = serde_json::json!({"hash_key": format!("shard-{index}")});
            let key = pbrs::wkt::Struct::from_json(&key.to_string()).expect("struct");
            let mut metadata = core_pb::Metadata::new();
            metadata.filter_metadata_mut().insert("envoy.lb", key);
            entry.set_metadata(metadata);
        })
    };
    let mut hashed = eds_cluster("c");
    hashed.set_lb_policy(cluster_pb::cluster::LbPolicy::RingHash);
    let mut header = route_pb::route_action::hash_policy::Header::new();
    header.set_header_name("user");
    let mut policy = route_pb::route_action::HashPolicy::new();
    policy.set_header(header);
    let mut action = to_cluster("c");
    action.hash_policy_mut().push(policy);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        item(Kind::Cluster, "c", &hashed),
        keyed(&backends),
    ]);
    let channel = connect(&plane).await;
    let owners = async || {
        let mut owners = Vec::new();
        for user in 0..20 {
            let mut request = Request::new(HelloRequest::new());
            let metadata = request.metadata_mut();
            metadata.insert("user", user.to_string()).expect("header");
            owners.push(hello(&channel, request).await.expect("call"));
        }
        owners
    };
    let before = owners().await;
    assert!(before.iter().collect::<BTreeSet<_>>().len() > 1);
    // Every shard moves to another address.
    plane.set([keyed(&next)]);
    eventually(async || {
        say(&channel).await.ok()?;
        let moved = next
            .iter()
            .any(|backend| backend.calls.load(Ordering::SeqCst) > 0);
        moved.then_some(())
    })
    .await;
    assert_eq!(owners().await, before);
}

/// The policy names the header, whatever the route would hash (A76).
#[tokio::test]
async fn a_policy_can_hash_a_header_itself() {
    use super::proto::xds::r#type::v3::TypedStruct;
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let mut custom = TypedStruct::new();
    custom.set_type_url("type.googleapis.com/ring_hash_experimental");
    custom.set_value(
        pbrs::wkt::Struct::from_json(r#"{"requestHashHeader": "user"}"#).expect("struct"),
    );
    let mut extension = core_pb::TypedExtensionConfig::new();
    extension.set_name("ring");
    extension.set_typed_config(any("xds.type.v3.TypedStruct", &custom));
    let mut choice = cluster_pb::load_balancing_policy::Policy::new();
    choice.set_typed_extension_config(extension);
    let mut policy = cluster_pb::LoadBalancingPolicy::new();
    policy.policies_mut().push(choice);
    let mut hashed = eds_cluster("c");
    hashed.set_load_balancing_policy(policy);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        item(Kind::Cluster, "c", &hashed),
        endpoints("c", &backends.each_ref().map(|backend| backend.address)),
    ]);
    let channel = connect(&plane).await;
    // Calls without the header share the first connection.
    let burst: Vec<_> = (0..20)
        .map(|_| {
            let channel = channel.clone();
            tokio::spawn(async move { say(&channel).await.expect("call") })
        })
        .collect();
    let mut used = BTreeSet::new();
    for call in burst {
        used.insert(call.await.expect("join"));
    }
    assert_eq!(used.len(), 1, "{used:?}");
    let mut used = BTreeSet::new();
    for user in 0..20 {
        let mut answers = BTreeSet::new();
        for _ in 0..3 {
            let mut request = Request::new(HelloRequest::new());
            let metadata = request.metadata_mut();
            metadata.insert("user", user.to_string()).expect("header");
            answers.insert(hello(&channel, request).await.expect("call"));
        }
        assert_eq!(answers.len(), 1, "user {user} moved between backends");
        used.extend(answers);
    }
    assert!(used.len() > 1, "every user hashed to {used:?}");
}

#[tokio::test]
async fn a_trusted_server_sets_the_authority() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    let mut action = to_cluster("c");
    let mut on = pbrs::wkt::BoolValue::new();
    on.set_value(true);
    action.set_auto_host_rewrite(on);
    let named = |name: &'static str| {
        edited("c", &[one.address], move |_, entry| {
            let mut endpoint = entry.endpoint().to_owned();
            endpoint.set_hostname(name);
            entry.set_endpoint(endpoint);
        })
    };
    plane.set([
        listener("svc", manager()),
        routes([route("/plain", to_cluster("c")), route("/", action)]),
        cluster("c"),
        named("shard-1.example:443"),
    ]);
    let untrusted = connect(&plane).await;
    say(&untrusted).await.expect("call");
    assert_eq!(*one.authority.lock().await, "svc");

    let resolver = bootstrap_with(&[plane.address], &["trusted_xds_server"]);
    let trusted = Channel::connect_uri("xds:///svc", resolver)
        .await
        .expect("connect");
    say(&trusted).await.expect("call");
    assert_eq!(*one.authority.lock().await, "shard-1.example:443");
    // What the application sets comes first.
    let own = trusted.clone().origin("own.example:80").expect("origin");
    say(&own).await.expect("call");
    assert_eq!(*one.authority.lock().await, "own.example:80");
    // A name that is no authority is as good as none.
    for bad in ["", "not a host"] {
        plane.set([named(bad)]);
        eventually(async || {
            say(&trusted).await.expect("call");
            (*one.authority.lock().await == "svc").then_some(())
        })
        .await;
        plane.set([named("back.example")]);
        eventually(async || {
            say(&trusted).await.expect("call");
            (*one.authority.lock().await == "back.example").then_some(())
        })
        .await;
    }
}

#[tokio::test]
async fn data_errors_stop_calls_if_the_bootstrap_says_so() {
    let one = backend("one").await;
    let mut bad = eds_cluster("c");
    bad.set_lb_policy(cluster_pb::cluster::LbPolicy::Maglev);
    let bad = item(Kind::Cluster, "c", &bad);
    for (features, fails) in [
        (
            &["fail_on_data_errors", "ignore_resource_deletion"][..],
            true,
        ),
        (&["ignore_resource_deletion"][..], false),
    ] {
        let plane = ControlPlane::start().await;
        plane.set([
            listener("svc", manager()),
            routes([route("/", to_cluster("c"))]),
            cluster("c"),
            endpoints("c", &[one.address]),
        ]);
        let resolver = bootstrap_with(&[plane.address], features);
        let channel = Channel::connect_uri("xds:///svc", resolver)
            .await
            .expect("connect");
        say(&channel).await.expect("call");
        plane.set([bad.clone()]);
        plane.rejection(Kind::Cluster).await;
        if fails {
            let status = eventually(async || say(&channel).await.err()).await;
            assert_eq!(status.code(), Code::Unavailable);
            assert!(status.message().contains("invalid xDS cluster"), "{status}");
            plane.set([cluster("c")]);
            eventually(async || say(&channel).await.ok()).await;
        } else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            say(&channel).await.expect("cached");
        }
        plane.remove(Kind::Cluster, "c");
        if fails {
            let status = eventually(async || say(&channel).await.err()).await;
            assert!(status.message().contains("does not exist"), "{status}");
        } else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            say(&channel).await.expect("cached");
        }
    }
}

fn regex(pattern: &str) -> matcher_pb::RegexMatcher {
    let mut rule = matcher_pb::RegexMatcher::new();
    rule.set_regex(pattern);
    rule
}

#[tokio::test]
async fn routes_by_regular_expression() {
    let by_path = backend("path").await;
    let by_header = backend("header").await;
    let rest = backend("rest").await;
    let plane = ControlPlane::start().await;
    let mut path = route("/", to_cluster("path"));
    path.r#match_mut()
        .set_safe_regex(regex("/[a-z.]+\\.Nobody/.*"));
    let mut whole = matcher_pb::StringMatcher::new();
    whole.set_safe_regex(regex("v[0-9]+"));
    // Ignored for a regex: `V2` below must not match.
    whole.set_ignore_case(true);
    let mut version = route_pb::HeaderMatcher::new();
    version.set_name("version");
    version.set_string_match(whole);
    let mut header = route("/", to_cluster("header"));
    header.r#match_mut().headers_mut().push(version);
    let table = |path: &route_pb::Route| {
        routes([path.clone(), header.clone(), route("/", to_cluster("rest"))])
    };
    plane.set([
        listener("svc", manager()),
        table(&path),
        cluster("path"),
        cluster("header"),
        cluster("rest"),
        endpoints("path", &[by_path.address]),
        endpoints("header", &[by_header.address]),
        endpoints("rest", &[rest.address]),
    ]);
    let channel = connect(&plane).await;
    for (version, want) in [("v2", "header"), ("v2-beta", "rest"), ("V2", "rest")] {
        let mut request = Request::new(HelloRequest::new());
        request
            .metadata_mut()
            .insert("version", version)
            .expect("header");
        assert_eq!(
            hello(&channel, request).await.expect("call"),
            want,
            "{version}"
        );
    }
    path.r#match_mut()
        .set_safe_regex(regex("/[a-z.]+\\.Greeter/.*"));
    plane.set([table(&path)]);
    eventually(async || (say(&channel).await.ok()? == "path").then_some(())).await;
}

#[tokio::test]
async fn aggregates_clusters_in_order() {
    let backup = backend("backup").await;
    let main = backend("main").await;
    let plane = ControlPlane::start().await;
    let mut members = aggregate_pb::ClusterConfig::new();
    members.clusters_mut().push("main");
    members.clusters_mut().push("backup");
    let mut custom = cluster_pb::cluster::CustomClusterType::new();
    custom.set_name("envoy.clusters.aggregate");
    custom.set_typed_config(any(
        "envoy.extensions.clusters.aggregate.v3.ClusterConfig",
        &members,
    ));
    let mut both = cluster_pb::Cluster::new();
    both.set_name("both");
    both.set_cluster_type(custom);
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("both"))]),
        item(Kind::Cluster, "both", &both),
        cluster("main"),
        cluster("backup"),
        endpoints("main", &[]),
        endpoints("backup", &[backup.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("backup"), "backup");
    plane.set([endpoints("main", &[main.address])]);
    eventually(async || (say(&channel).await.ok()? == "main").then_some(())).await;
}

#[tokio::test]
async fn starts_while_the_control_plane_is_down() {
    let one = backend("one").await;
    let reserved = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = reserved.local_addr().expect("address");
    drop(reserved);
    let channel = Channel::connect_uri("xds:///svc", bootstrap(&[address]))
        .await
        .expect("a channel that can recover");
    let status = say(&channel).await.expect_err("no configuration");
    assert_eq!(status.code(), Code::Unavailable);
    assert!(status.message().contains("unreachable"), "{status}");

    let plane = ControlPlane::on(TcpListener::bind(address).await.expect("rebind"));
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    eventually(async || say(&channel).await.ok()).await;
    // Losing the control plane again leaves the last configuration in place.
    drop(plane);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(say(&channel).await.expect("cached"), "one");
}

#[tokio::test]
async fn falls_back_to_the_next_server() {
    let one = backend("one").await;
    let reserved = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead = reserved.local_addr().expect("address");
    drop(reserved);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let channel = Channel::connect_uri("xds:///svc", bootstrap(&[dead, plane.address]))
        .await
        .expect("connect");
    assert_eq!(say(&channel).await.expect("call"), "one");
}

#[tokio::test]
async fn tries_every_address_of_an_endpoint() {
    let one = backend("one").await;
    let dead = {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        listener.local_addr().expect("address")
    };
    let v6: SocketAddr = "[2001:db8::1]:80".parse().expect("address");
    let with = |alternates: &[SocketAddr]| {
        let mut assignment = assignment("c", &[(0, "a", 1, &[dead])]);
        let mut group = assignment.endpoints().get(0).expect("group").to_owned();
        let mut entry = group.lb_endpoints().get(0).expect("endpoint").to_owned();
        let mut endpoint = entry.endpoint().to_owned();
        for address in alternates {
            let mut other = endpoint_pb::endpoint::AdditionalAddress::new();
            other.set_address(socket_address(*address));
            endpoint.additional_addresses_mut().push(other);
        }
        entry.set_endpoint(endpoint);
        group.lb_endpoints_mut().clear();
        group.lb_endpoints_mut().push(entry);
        assignment.endpoints_mut().clear();
        assignment.endpoints_mut().push(group);
        item(Kind::Endpoints, "c", &assignment)
    };
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        with(&[v6, one.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(say(&channel).await.expect("call"), "one");
    plane.set([with(&[one.address, dead])]);
    let error = plane.rejection(Kind::Endpoints).await;
    assert!(error.contains("duplicate endpoint address"), "{error}");
    assert_eq!(say(&channel).await.expect("call"), "one");
}

#[tokio::test]
async fn runs_interceptors_once_before_routing() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    let mut tagged = route("/", to_cluster("second"));
    let mut rule = route_pb::HeaderMatcher::new();
    rule.set_name("added");
    rule.set_present_match(true);
    tagged.match_mut().headers_mut().push(rule);
    plane.set([
        listener("svc", manager()),
        routes([tagged, route("/", to_cluster("first"))]),
        cluster("first"),
        cluster("second"),
        endpoints("first", &[one.address]),
        endpoints("second", &[two.address]),
    ]);
    let runs = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&runs);
    let channel = connect(&plane)
        .await
        .intercept(move |call: &mut crate::Outgoing<'_>| {
            seen.fetch_add(1, Ordering::SeqCst);
            call.metadata_mut().insert("added", "1")?;
            Ok(())
        });
    assert_eq!(say(&channel).await.expect("call"), "two");
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

mod lrs;
#[cfg(feature = "otel")]
mod metrics;
mod server;
mod session;
mod status;
mod tls;
#[cfg(feature = "tonic")]
mod tonic_client;
