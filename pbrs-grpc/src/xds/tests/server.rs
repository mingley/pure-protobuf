//! Servers that the control plane configures.

use super::super::inbound::{self, Inbound};
use super::super::proto::envoy::config::rbac::v3 as rbac_pb;
use super::super::proto::envoy::extensions::filters::http::rbac::v3 as rbac_filter_pb;
use super::super::proto::envoy::extensions::transport_sockets::tls::v3 as tls_pb;
use super::super::proto::xds as xds_pb;
use super::super::{ServingMode, XdsServerConfig, security};
use super::tls::{Files, bundles, instance};
use super::*;
use crate::authz::{AuditEvent, AuditLogger, AuditLoggerFactory, PolicyError};
use crate::telemetry::{LifecycleObserver, RejectionEvent};
use crate::tls::fixtures as pki;
use crate::{ClientTls, Identity};
use pbrs::Serialize as _;
use tokio::sync::{mpsc, oneshot};

struct Server {
    address: SocketAddr,
    modes: mpsc::UnboundedReceiver<ServingMode>,
    stop: Option<oneshot::Sender<()>>,
    rejections: Arc<AtomicUsize>,
    task: JoinHandle<Result<(), Status>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Rejections(Arc<AtomicUsize>);

impl LifecycleObserver for Rejections {
    fn on_rejection(&self, _: &RejectionEvent<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Server {
    async fn start(plane: &ControlPlane, files: Option<&Files>) -> Self {
        Self::with(plane, files, |config| config).await
    }

    async fn with(
        plane: &ControlPlane,
        files: Option<&Files>,
        change: impl FnOnce(XdsServerConfig) -> XdsServerConfig,
    ) -> Self {
        let providers = files.map(|files| {
            serde_json::json!({
                "files": {"plugin_name": "file_watcher", "config": {
                    "ca_certificate_file": files.path("ca"),
                    "certificate_file": files.path("server"),
                    "private_key_file": files.path("server-key"),
                    "refresh_interval": "0s",
                }},
            })
        });
        let json = serde_json::json!({
            "xds_servers": [{
                "server_uri": plane.address.to_string(),
                "channel_creds": [{"type": "insecure"}],
            }],
            "server_listener_resource_name_template": "server/%s",
            "certificate_providers": providers,
        });
        let bootstrap = XdsBootstrap::from_json(&json.to_string()).expect("bootstrap");
        let (sender, modes) = mpsc::unbounded_channel();
        let config = change(XdsServerConfig::new().bootstrap(bootstrap).on_mode_change(
            move |_, mode| {
                sender.send(mode.clone()).ok();
            },
        ));
        let socket = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = socket.local_addr().expect("address");
        let (stop, stopped) = oneshot::channel::<()>();
        let rejections = Arc::new(AtomicUsize::new(0));
        let router = Router::new()
            .observer(Rejections(Arc::clone(&rejections)))
            .max_connection_age_grace(Duration::from_millis(100))
            .add_service(GreeterServer::new(Backend {
                tag: "up",
                calls: Arc::default(),
                authority: Arc::default(),
                fail: AtomicU32::new(0),
                delay: Duration::ZERO,
            }));
        let task = tokio::spawn(router.serve_xds(
            socket,
            async {
                stopped.await.ok();
            },
            config,
        ));
        Self {
            address,
            modes,
            stop: Some(stop),
            rejections,
            task,
        }
    }

    async fn mode(&mut self) -> ServingMode {
        tokio::time::timeout(Duration::from_secs(10), self.modes.recv())
            .await
            .expect("the mode changes")
            .expect("the server runs")
    }

    async fn serving(&mut self) {
        let mode = self.mode().await;
        assert!(matches!(mode, ServingMode::Serving), "{mode:?}");
    }

    async fn not_serving(&mut self) -> String {
        match self.mode().await {
            ServingMode::NotServing(status) => status.message().to_owned(),
            ServingMode::Serving => panic!("the server is serving"),
        }
    }

    async fn client(&self) -> Channel {
        Channel::connect(&self.address.to_string())
            .await
            .expect("connect")
    }

    fn name(&self) -> String {
        format!("server/{}", self.address)
    }

    /// A listener with these chains on this server's address.
    fn item(&self, listener: listener_pb::Listener) -> Item {
        let mut listener = listener;
        listener.set_name(self.name());
        listener.set_address(socket_address(self.address));
        item(Kind::Listener, &self.name(), &listener)
    }
}

fn chain(mut hcm: hcm_pb::HttpConnectionManager) -> listener_pb::FilterChain {
    hcm.http_filters_mut().push(filter(
        "router",
        "envoy.extensions.filters.http.router.v3.Router",
        &router_pb::Router::new(),
    ));
    let mut network = listener_pb::Filter::new();
    network.set_name("hcm");
    network.set_typed_config(any(
        "envoy.extensions.filters.network.http_connection_manager.v3.HttpConnectionManager",
        &hcm,
    ));
    let mut chain = listener_pb::FilterChain::new();
    chain.filters_mut().push(network);
    chain
}

fn only(chain: listener_pb::FilterChain) -> listener_pb::Listener {
    let mut listener = listener_pb::Listener::new();
    listener.set_default_filter_chain(chain);
    listener
}

fn handle(prefix: &str) -> route_pb::Route {
    let mut rule = route_pb::RouteMatch::new();
    rule.set_prefix(prefix);
    let mut route = route_pb::Route::new();
    route.set_match(rule);
    route.set_non_forwarding_action(route_pb::NonForwardingAction::new());
    route
}

fn allow_all() -> (rbac_pb::Permission, rbac_pb::Principal) {
    let mut permission = rbac_pb::Permission::new();
    permission.set_any(true);
    let mut principal = rbac_pb::Principal::new();
    principal.set_any(true);
    (permission, principal)
}

fn rules(
    action: rbac_pb::r_b_a_c::Action,
    permission: rbac_pb::Permission,
    principal: rbac_pb::Principal,
) -> rbac_filter_pb::RBAC {
    let mut policy = rbac_pb::Policy::new();
    policy.permissions_mut().push(permission);
    policy.principals_mut().push(principal);
    let mut rules = rbac_pb::RBAC::new();
    rules.set_action(action);
    rules.policies_mut().insert("only", policy);
    let mut filter = rbac_filter_pb::RBAC::new();
    filter.set_rules(rules);
    filter
}

fn guarded(config: &rbac_filter_pb::RBAC) -> hcm_pb::HttpConnectionManager {
    let mut hcm = manager();
    hcm.http_filters_mut().push(filter(
        "guard",
        "envoy.extensions.filters.http.rbac.v3.RBAC",
        config,
    ));
    hcm
}

async fn code(channel: &Channel) -> Code {
    say(channel).await.map_or_else(|s| s.code(), |_| Code::Ok)
}

#[tokio::test]
async fn serves_only_what_the_control_plane_configures() {
    let plane = ControlPlane::start().await;
    let mut server = Server::start(&plane, None).await;
    let reason = server.not_serving().await;
    assert!(reason.contains("does not exist"), "{reason}");
    assert!(
        Channel::connect(&server.address.to_string()).await.is_err()
            || say(&server.client().await).await.is_err()
    );

    plane.set([
        server.item(only(chain(manager()))),
        routes([
            handle("/helloworld.Greeter/Say"),
            route("/", to_cluster("c")),
        ]),
    ]);
    server.serving().await;
    let channel = server.client().await;
    assert_eq!(say(&channel).await.expect("served"), "up");
    // The second route forwards, which a server cannot do.
    let status = channel
        .server_streaming::<_, HelloReply>(SERVER, Request::new(HelloRequest::new()))
        .await
        .expect_err("wrong action");
    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(server.rejections.load(Ordering::SeqCst), 1);

    // New routes apply to the connection that is already open.
    plane.set([routes([handle(BIDI)])]);
    eventually(async || (code(&channel).await == Code::Unavailable).then_some(())).await;
    plane.set([routes([handle("/")])]);
    eventually(async || say(&channel).await.ok()).await;

    // A listener for another address is not this server's.
    let mut other = only(chain(manager()));
    other.set_name(server.name());
    other.set_address(socket_address("127.0.0.1:1".parse().expect("address")));
    plane.set([item(Kind::Listener, &server.name(), &other)]);
    let reason = server.not_serving().await;
    assert!(reason.contains("127.0.0.1:1"), "{reason}");
    eventually(async || say(&channel).await.err()).await;

    plane.set([server.item(only(chain(manager())))]);
    server.serving().await;
    eventually(async || say(&channel).await.ok()).await;
    plane.remove(Kind::Listener, &server.name());
    server.not_serving().await;
    // So is one for clients.
    let name = server.name();
    plane.set([listener(&name, manager())]);
    let reason = server.not_serving().await;
    assert!(reason.contains("for clients"), "{reason}");
}

#[tokio::test]
async fn a_new_listener_drains_connections_without_ending_calls() {
    let plane = ControlPlane::start().await;
    let mut server = Server::start(&plane, None).await;
    server.not_serving().await;
    plane.set([server.item(only(chain(manager()))), routes([handle("/")])]);
    server.serving().await;
    let channel = server.client().await;
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    sender.send(HelloRequest::new()).await.expect("send");
    let mut replies = call.await.expect("open").into_inner();
    assert!(replies.message().await.expect("first").is_some());

    // The new listener refuses everything, so an answer to a new call shows
    // which connection it used.
    let (permission, principal) = allow_all();
    let deny = rules(rbac_pb::r_b_a_c::Action::Deny, permission, principal);
    plane.set([server.item(only(chain(guarded(&deny))))]);
    eventually(async || (code(&channel).await == Code::PermissionDenied).then_some(())).await;
    // Longer than the grace for stopping.
    tokio::time::sleep(Duration::from_millis(300)).await;
    sender.send(HelloRequest::new()).await.expect("send");
    assert!(replies.message().await.expect("old call").is_some());

    // Stopping the server does not wait for the ten minutes.
    server.stop.take().expect("running").send(()).ok();
    let result = tokio::time::timeout(Duration::from_secs(5), &mut server.task).await;
    result.expect("stops").expect("joins").expect("clean");
    assert!(replies.message().await.is_err());
}

#[tokio::test]
async fn enforces_access_rules_and_overrides() {
    let plane = ControlPlane::start().await;
    let mut server = Server::start(&plane, None).await;
    server.not_serving().await;
    let (_, anyone) = allow_all();
    let mut with_header = rbac_pb::Permission::new();
    let mut rule = route_pb::HeaderMatcher::new();
    rule.set_name("X-Team");
    rule.set_exact_match("infra");
    with_header.set_header(rule);
    let allow = rules(rbac_pb::r_b_a_c::Action::Allow, with_header, anyone);

    // One route swaps the rules for none at all.
    let mut open = handle(SERVER);
    open.typed_per_filter_config_mut().insert(
        "guard",
        any(
            "envoy.extensions.filters.http.rbac.v3.RBACPerRoute",
            &rbac_filter_pb::RBACPerRoute::new(),
        ),
    );
    plane.set([
        server.item(only(chain(guarded(&allow)))),
        routes([open, handle("/")]),
    ]);
    server.serving().await;
    let channel = server.client().await;
    assert_eq!(code(&channel).await, Code::PermissionDenied);
    let mut request = Request::new(HelloRequest::new());
    request
        .metadata_mut()
        .insert("x-team", "infra")
        .expect("header");
    assert_eq!(hello(&channel, request).await.expect("allowed"), "up");
    channel
        .server_streaming::<_, HelloReply>(SERVER, Request::new(HelloRequest::new()))
        .await
        .expect("no rules on this route");
    assert_eq!(server.rejections.load(Ordering::SeqCst), 1);
}

fn downstream(require: bool) -> tls_pb::DownstreamTlsContext {
    let mut roots = tls_pb::CertificateValidationContext::new();
    roots.set_ca_certificate_provider_instance(instance("files"));
    let mut common = tls_pb::CommonTlsContext::new();
    common.set_tls_certificate_provider_instance(instance("files"));
    common.set_validation_context(roots);
    let mut context = tls_pb::DownstreamTlsContext::new();
    context.set_common_tls_context(common);
    let mut value = pbrs::wkt::BoolValue::new();
    value.set_value(require);
    context.set_require_client_certificate(value);
    context
}

fn secured(
    mut chain: listener_pb::FilterChain,
    context: &tls_pb::DownstreamTlsContext,
) -> listener_pb::FilterChain {
    let mut socket = core_pb::TransportSocket::new();
    socket.set_name("envoy.transport_sockets.tls");
    socket.set_typed_config(any(
        "envoy.extensions.transport_sockets.tls.v3.DownstreamTlsContext",
        context,
    ));
    chain.set_transport_socket(socket);
    chain
}

#[tokio::test]
async fn authenticates_clients() {
    let files = Files::new("server").await;
    files.write("server", pki::SERVER_GOOD_CRT).await;
    files.write("server-key", pki::SERVER_GOOD_KEY).await;
    let plane = ControlPlane::start().await;
    let mut server = Server::start(&plane, Some(&files)).await;
    server.not_serving().await;
    let (anything, _) = allow_all();
    let mut name = matcher_pb::StringMatcher::new();
    name.set_exact(pki::CLIENT_SPIFFE_ID);
    let mut authenticated = rbac_pb::principal::Authenticated::new();
    authenticated.set_principal_name(name);
    let mut principal = rbac_pb::Principal::new();
    principal.set_authenticated(authenticated);
    let config = rules(rbac_pb::r_b_a_c::Action::Allow, anything, principal);
    let setup = |require| only(secured(chain(guarded(&config)), &downstream(require)));
    plane.set([server.item(setup(false)), routes([handle("/")])]);
    server.serving().await;

    let address = server.address.to_string();
    let attempt = async |identity: Option<(&str, &str)>| {
        let tls = match identity {
            None => ClientTls::ca("localhost", pki::CA),
            Some((certificate, key)) => {
                let identity = Identity::from_pem(certificate, key).expect("identity");
                ClientTls::ca_mtls("localhost", pki::CA, identity)
            }
        }
        .expect("client tls");
        match Channel::connect_tls(&address, tls).await {
            Ok(channel) => code(&channel).await,
            Err(status) => status.code(),
        }
    };
    let named = Some((pki::CLIENT_SPIFFE_CRT, pki::CLIENT_SPIFFE_KEY));
    let unnamed = Some((pki::CLIENT_GOOD_CRT, pki::CLIENT_GOOD_KEY));
    assert_eq!(attempt(named).await, Code::Ok);
    assert_eq!(attempt(unnamed).await, Code::PermissionDenied);
    assert_eq!(attempt(None).await, Code::PermissionDenied);
    // Plaintext does not get past the handshake.
    let plain = Channel::connect(&address).await;
    assert!(plain.is_err() || say(&plain.expect("channel")).await.is_err());

    plane.set([server.item(setup(true))]);
    eventually(async || (attempt(None).await == Code::Unauthenticated).then_some(())).await;
    assert_eq!(attempt(named).await, Code::Ok);

    // The certificate is read again for new connections.
    files.write("server", pki::SERVER_SPIFFE_CRT).await;
    files.write("server-key", pki::SERVER_SPIFFE_KEY).await;
    let identity =
        Identity::from_pem(pki::CLIENT_SPIFFE_CRT, pki::CLIENT_SPIFFE_KEY).expect("identity");
    let tls = ClientTls::ca_mtls_spiffe("localhost", pki::CA, pki::SERVER_SPIFFE_ID, identity)
        .expect("client tls");
    let channel = Channel::connect_tls(&address, tls).await.expect("rotated");
    assert_eq!(code(&channel).await, Code::Ok);
}

/// A87: the trust domain of a client decides which certificates vouch for it.
#[tokio::test]
async fn authenticates_clients_by_trust_domain() {
    let files = Files::new("server-spiffe").await;
    files.write("cert", pki::SERVER_GOOD_CRT).await;
    files.write("key", pki::SERVER_GOOD_KEY).await;
    let json = serde_json::json!({
        "xds_servers": [{"server_uri": "a:1", "channel_creds": [{"type": "insecure"}]}],
        "certificate_providers": {"files": {"plugin_name": "file_watcher", "config": {
            "ca_certificate_file": files.path("ca"),
            "spiffe_trust_bundle_map_file": files.path("bundles"),
            "certificate_file": files.path("cert"),
            "private_key_file": files.path("key"),
            "refresh_interval": "0s",
        }}},
    });
    let bootstrap = XdsBootstrap::from_json(&json.to_string()).expect("bootstrap");
    let accepts = async |require: bool, client: Option<(&str, &str)>| {
        let chain = secured(listener_pb::FilterChain::new(), &downstream(require));
        let security = security::parse_server(&chain.transport_socket()).expect("valid");
        security.check(&bootstrap).expect("usable");
        let server = security.server_tls(&bootstrap).expect("server");
        let client = match client {
            None => ClientTls::ca("localhost", pki::CA),
            Some((certificate, key)) => {
                let identity = Identity::from_pem(certificate, key).expect("identity");
                ClientTls::ca_mtls("localhost", pki::CA, identity)
            }
        }
        .expect("client");
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let connect = async {
            let tcp = tokio::net::TcpStream::connect(address).await.expect("tcp");
            client.connect(tcp).await.ok()
        };
        let accept = async {
            let (tcp, _) = listener.accept().await.expect("accept");
            server.accept(tcp).await.is_ok()
        };
        tokio::join!(connect, accept).1
    };
    let named = Some((pki::CLIENT_SPIFFE_CRT, pki::CLIENT_SPIFFE_KEY));
    let unnamed = Some((pki::CLIENT_GOOD_CRT, pki::CLIENT_GOOD_KEY));
    assert!(!accepts(false, None).await, "no bundles, no handshake");
    files.write("bundles", &bundles("other.example")).await;
    assert!(!accepts(true, named).await);
    files.write("bundles", &bundles("example.org")).await;
    assert!(accepts(true, named).await);
    assert!(!accepts(true, unnamed).await);
    assert!(
        !accepts(false, unnamed).await,
        "optional, but still checked"
    );
    assert!(!accepts(true, None).await);
    assert!(accepts(false, None).await);
}

#[tokio::test]
async fn uses_the_fallback_tls_when_none_is_configured() {
    let plane = ControlPlane::start().await;
    let identity =
        Identity::from_pem(pki::SERVER_GOOD_CRT, pki::SERVER_GOOD_KEY).expect("identity");
    let tls = crate::ServerTls::new(identity).expect("tls");
    let mut server = Server::with(&plane, None, |config| config.fallback_tls(tls)).await;
    server.not_serving().await;
    let mut hcm = manager();
    let mut host = route_pb::VirtualHost::new();
    host.domains_mut().push("*");
    host.routes_mut().push(handle("/"));
    let mut config = route_pb::RouteConfiguration::new();
    config.virtual_hosts_mut().push(host);
    hcm.set_route_config(config);
    plane.set([server.item(only(chain(hcm)))]);
    server.serving().await;
    let tls = ClientTls::ca("localhost", pki::CA).expect("client tls");
    let channel = Channel::connect_tls(&server.address.to_string(), tls)
        .await
        .expect("connect");
    assert_eq!(code(&channel).await, Code::Ok);
}

#[tokio::test]
async fn a_server_needs_a_name_template() {
    let json =
        r#"{"xds_servers": [{"server_uri": "a:1", "channel_creds": [{"type": "insecure"}]}]}"#;
    let bootstrap = XdsBootstrap::from_json(json).expect("bootstrap");
    let socket = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let error = Router::new()
        .serve_xds(
            socket,
            std::future::pending(),
            XdsServerConfig::new().bootstrap(bootstrap),
        )
        .await
        .expect_err("no template");
    assert_eq!(error.code(), Code::InvalidArgument);
}

// Audit logs.

struct Sink(mpsc::UnboundedSender<AuditEvent>);

impl AuditLogger for Sink {
    fn name(&self) -> &str {
        "xds_test_sink"
    }

    fn log(&self, event: &AuditEvent) {
        self.0.send(event.clone()).ok();
    }
}

impl AuditLoggerFactory for Sink {
    fn name(&self) -> &str {
        "xds_test_sink"
    }

    fn build(&self, config: &serde_json::Value) -> Result<Box<dyn AuditLogger>, PolicyError> {
        assert_eq!(config["level"], "high");
        Ok(Box::new(Self(self.0.clone())))
    }
}

#[tokio::test]
async fn audits_decisions() {
    let (sender, mut events) = mpsc::unbounded_channel();
    crate::authz::register_audit_logger_factory(Arc::new(Sink(sender)));
    let plane = ControlPlane::start().await;
    let mut server = Server::start(&plane, None).await;
    server.not_serving().await;
    let (permission, principal) = allow_all();
    let mut config = rules(rbac_pb::r_b_a_c::Action::Deny, permission, principal);
    let logger = |url: &str, optional| {
        let mut custom = xds_pb::r#type::v3::TypedStruct::new();
        custom.set_type_url(url);
        custom.set_value(pbrs::wkt::Struct::from_json(r#"{"level": "high"}"#).expect("struct"));
        let mut extension = core_pb::TypedExtensionConfig::new();
        extension.set_name("log");
        extension.set_typed_config(any("xds.type.v3.TypedStruct", &custom));
        let mut logger = rbac_pb::r_b_a_c::audit_logging_options::AuditLoggerConfig::new();
        logger.set_audit_logger(extension);
        logger.set_is_optional(optional);
        logger
    };
    let mut options = rbac_pb::r_b_a_c::AuditLoggingOptions::new();
    options.set_audit_condition(
        rbac_pb::r_b_a_c::audit_logging_options::AuditCondition::OnDenyAndAllow,
    );
    options
        .logger_configs_mut()
        .push(logger("grpc.authz.audit_logging/xds_test_sink", false));
    options.logger_configs_mut().push(logger("x/nobody", true));
    config.rules_mut().set_audit_logging_options(options);
    plane.set([
        server.item(only(chain(guarded(&config)))),
        routes([handle("/")]),
    ]);
    server.serving().await;
    assert_eq!(code(&server.client().await).await, Code::PermissionDenied);
    let event = events.recv().await.expect("event");
    assert_eq!(
        event,
        AuditEvent {
            rpc_method: UNARY.to_owned(),
            principal: String::new(),
            policy_name: "guard".to_owned(),
            matched_rule: "only".to_owned(),
            authorized: false,
        }
    );
}

// Parsing and matching.

fn parse(listener: &mut listener_pb::Listener) -> Result<Inbound, String> {
    listener.set_name("l");
    if !listener.has_address() {
        listener.set_address(socket_address("0.0.0.0:80".parse().expect("address")));
    }
    inbound::parse(listener, &listener.serialize().expect("serialize"))
}

fn range(text: &str) -> core_pb::CidrRange {
    let (address, bits) = text.split_once('/').expect("prefix");
    let mut range = core_pb::CidrRange::new();
    range.set_address_prefix(address);
    range.set_prefix_len(u32_value(bits.parse().expect("bits")));
    range
}

type Rule = listener_pb::FilterChainMatch;

fn matching(rules: &[&dyn Fn(&mut Rule)]) -> listener_pb::Listener {
    let mut listener = listener_pb::Listener::new();
    for change in rules {
        let mut rule = Rule::new();
        change(&mut rule);
        let mut chain = chain(manager());
        chain.set_filter_chain_match(rule);
        listener.filter_chains_mut().push(chain);
    }
    listener
}

#[test]
fn picks_the_most_specific_filter_chain() {
    use listener_pb::filter_chain_match::ConnectionSourceType;
    let mut listener = matching(&[
        &|_| {},
        &|rule| rule.prefix_ranges_mut().push(range("10.0.0.0/8")),
        &|rule| rule.prefix_ranges_mut().push(range("10.1.0.0/16")),
        &|rule| {
            rule.prefix_ranges_mut().push(range("10.1.0.0/16"));
            rule.set_source_type(ConnectionSourceType::SameIpOrLoopback);
        },
        &|rule| {
            rule.prefix_ranges_mut().push(range("10.1.0.0/16"));
            rule.source_prefix_ranges_mut()
                .push(range("192.168.0.0/16"));
        },
        &|rule| {
            rule.prefix_ranges_mut().push(range("10.1.0.0/16"));
            rule.source_prefix_ranges_mut()
                .push(range("192.168.0.0/16"));
            rule.source_ports_mut().push(7);
        },
        &|rule| rule.prefix_ranges_mut().push(range("2001:db8::/32")),
        // Cannot be checked, so it never matches.
        &|rule| {
            rule.prefix_ranges_mut().push(range("10.1.2.3/32"));
            rule.server_names_mut().push("a");
        },
        // Takes the place of a chain that names no transport.
        &|rule| rule.prefix_ranges_mut().push(range("172.16.0.0/12")),
        &|rule| {
            rule.prefix_ranges_mut().push(range("172.16.0.0/12"));
            rule.set_transport_protocol("raw_buffer");
        },
    ]);
    let parsed = parse(&mut listener).expect("valid");
    for (local, remote, want) in [
        ("9.9.9.9:80", "8.8.8.8:1", Some(0)),
        ("10.9.9.9:80", "8.8.8.8:1", Some(1)),
        ("10.1.2.3:80", "8.8.8.8:1", Some(2)),
        ("10.1.2.3:80", "10.1.2.3:1", Some(3)),
        ("10.1.2.3:80", "127.0.0.1:1", Some(3)),
        ("10.1.2.3:80", "192.168.1.1:1", Some(4)),
        ("10.1.2.3:80", "192.168.1.1:7", Some(5)),
        ("[::ffff:10.1.2.3]:80", "[::ffff:192.168.1.1]:7", Some(5)),
        ("[2001:db8::1]:80", "[2001:db8::2]:1", Some(6)),
        ("[2001:db9::1]:80", "[2001:db8::2]:1", Some(0)),
        ("172.16.0.1:80", "8.8.8.8:1", Some(8)),
    ] {
        let local = local.parse().expect("local");
        let remote = remote.parse().expect("remote");
        assert_eq!(parsed.select(local, remote), want, "{local} {remote}");
    }

    // Without a match, the default chain or nothing.
    let mut listener = matching(&[&|rule| rule.source_ports_mut().push(7)]);
    let local = "10.0.0.1:80".parse().expect("local");
    let remote = "10.0.0.2:8".parse().expect("remote");
    let select = |listener: &mut _| parse(listener).expect("valid").select(local, remote);
    assert_eq!(select(&mut listener), None);
    listener.set_default_filter_chain(chain(manager()));
    assert_eq!(select(&mut listener), Some(1));
}

#[test]
fn rejects_listeners_it_cannot_honor() {
    let whole = |change: &dyn Fn(&mut listener_pb::Listener)| {
        let mut listener = only(chain(manager()));
        change(&mut listener);
        parse(&mut listener)
    };
    let mut fault_only = manager();
    fault_only.http_filters_mut().push(filter(
        "fault",
        "envoy.extensions.filters.http.fault.v3.HTTPFault",
        &fault_pb::HTTPFault::new(),
    ));
    let mut server_name = downstream(false);
    let mut rule = matcher_pb::StringMatcher::new();
    rule.set_exact("a");
    server_name
        .common_tls_context_mut()
        .validation_context_mut()
        .match_subject_alt_names_mut()
        .push(rule);
    let mut no_roots = downstream(true);
    no_roots
        .common_tls_context_mut()
        .set_validation_context(tls_pb::CertificateValidationContext::new());
    let mut no_identity = tls_pb::DownstreamTlsContext::new();
    no_identity.set_common_tls_context(tls_pb::CommonTlsContext::new());
    for (want, result) in [
        (
            "listener_filters",
            whole(&|l| {
                l.listener_filters_mut()
                    .push(listener_pb::ListenerFilter::new())
            }),
        ),
        ("same match", parse(&mut matching(&[&|_| {}, &|_| {}]))),
        (
            "too long",
            parse(&mut matching(&[&|r| {
                r.prefix_ranges_mut().push(range("10.0.0.0/33"));
            }])),
        ),
        (
            "no filter chain",
            parse(&mut matching(&[&|r| r.set_transport_protocol("tls")])),
        ),
        (
            "no HttpConnectionManager",
            parse(&mut only(listener_pb::FilterChain::new())),
        ),
        ("unsupported type", parse(&mut only(chain(fault_only)))),
        (
            "use RBAC",
            parse(&mut only(secured(chain(manager()), &server_name))),
        ),
        (
            "root certificates",
            parse(&mut only(secured(chain(manager()), &no_roots))),
        ),
        (
            "tls_certificate_provider_instance",
            parse(&mut only(secured(chain(manager()), &no_identity))),
        ),
    ] {
        let error = result.expect_err(want);
        assert!(error.contains(want), "{want}: {error}");
    }
}

#[test]
fn rejects_access_rules_it_cannot_honor() {
    type Change = fn(&mut rbac_filter_pb::RBAC);
    fn permit(filter: &mut rbac_filter_pb::RBAC, permission: rbac_pb::Permission) {
        let mut policy = rbac_pb::Policy::new();
        policy.permissions_mut().push(permission);
        policy.principals_mut().push(allow_all().1);
        filter.rules_mut().policies_mut().insert("only", policy);
    }
    fn with_header(filter: &mut rbac_filter_pb::RBAC, name: &str) {
        let mut rule = route_pb::HeaderMatcher::new();
        rule.set_name(name);
        rule.set_present_match(true);
        let mut inner = rbac_pb::Permission::new();
        inner.set_header(rule);
        let mut not = rbac_pb::Permission::new();
        not.set_not_rule(inner);
        permit(filter, not);
    }
    let cases: [(&str, Change); 8] = [
        ("matcher", |filter| {
            filter.set_matcher(xds_pb::r#type::matcher::v3::Matcher::new());
        }),
        ("no supported rule", |filter| {
            permit(filter, rbac_pb::Permission::new());
        }),
        ("is empty", |filter| {
            let mut all = rbac_pb::Permission::new();
            all.set_and_rules(rbac_pb::permission::Set::new());
            permit(filter, all);
        }),
        ("grpc-timeout", |filter| with_header(filter, "grpc-timeout")),
        (":scheme", |filter| with_header(filter, ":Scheme")),
        ("x-bin", |filter| with_header(filter, "x-bin")),
        ("conditions", |filter| {
            let mut policy = rbac_pb::Policy::new();
            let (permission, principal) = allow_all();
            policy.permissions_mut().push(permission);
            policy.principals_mut().push(principal);
            policy.set_condition(super::super::proto::google::api::expr::v1alpha1::Expr::new());
            filter.rules_mut().policies_mut().insert("only", policy);
        }),
        ("unknown RBAC action", |filter| {
            filter
                .rules_mut()
                .set_action(rbac_pb::r_b_a_c::Action::from(9));
        }),
    ];
    let (permission, principal) = allow_all();
    let good = rules(rbac_pb::r_b_a_c::Action::Allow, permission, principal);
    parse(&mut only(chain(guarded(&good)))).expect("valid");
    for (want, change) in cases {
        let mut bad = good.clone();
        change(&mut bad);
        let error = parse(&mut only(chain(guarded(&bad)))).expect_err(want);
        assert!(error.contains(want), "{want}: {error}");
    }
}
