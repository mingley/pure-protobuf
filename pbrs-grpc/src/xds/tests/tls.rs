//! Clusters whose `transport_socket` asks for TLS.

use super::super::proto::envoy::extensions::transport_sockets::tls::v3 as tls_pb;
use super::super::security;
use super::*;
use crate::tls::fixtures as pki;
use crate::{ClientTls, Identity, ServerTls};
use std::path::PathBuf;

/// Certificate files that a test can replace. Deleted at the end.
pub(super) struct Files {
    directory: PathBuf,
}

impl Files {
    pub(super) async fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("pbrs-xds-{name}-{}", std::process::id()));
        tokio::fs::create_dir_all(&directory).await.expect("mkdir");
        let files = Self { directory };
        files.write("ca", pki::CA).await;
        files.write("cert", pki::CLIENT_GOOD_CRT).await;
        files.write("key", pki::CLIENT_GOOD_KEY).await;
        files
    }

    pub(super) fn path(&self, name: &str) -> String {
        self.directory.join(name).display().to_string()
    }

    pub(super) async fn write(&self, name: &str, text: &str) {
        tokio::fs::write(self.path(name), text)
            .await
            .expect("write");
    }

    fn bootstrap(&self, server: &str) -> XdsBootstrap {
        let json = serde_json::json!({
            "xds_servers": [{"server_uri": server, "channel_creds": [{"type": "insecure"}]}],
            "certificate_providers": {
                "files": {"plugin_name": "file_watcher", "config": {
                    "ca_certificate_file": self.path("ca"),
                    "certificate_file": self.path("cert"),
                    "private_key_file": self.path("key"),
                    "refresh_interval": "0s",
                }},
                "other": {"plugin_name": "somebody.elses"},
            },
        });
        XdsBootstrap::from_json(&json.to_string()).expect("bootstrap")
    }

    async fn connect(&self, plane: &ControlPlane) -> Channel {
        let bootstrap = self.bootstrap(&plane.address.to_string());
        let resolver = ResolverConfig::static_only().with_xds_bootstrap(bootstrap);
        tokio::time::timeout(
            Duration::from_secs(10),
            Channel::connect_uri("xds:///svc", resolver),
        )
        .await
        .expect("first configuration arrives")
        .expect("connect")
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        #[allow(clippy::disallowed_methods, reason = "drop cannot await")]
        std::fs::remove_dir_all(&self.directory).ok();
    }
}

/// A SPIFFE trust bundle map in which `domain` has the CA of these tests.
pub(super) fn bundles(domain: &str) -> String {
    let der: String = pki::CA.lines().filter(|l| !l.starts_with('-')).collect();
    let key = serde_json::json!({"kty": "EC", "use": "x509-svid", "x5c": [der]});
    serde_json::json!({"trust_domains": {domain: {"keys": [key]}}}).to_string()
}

/// Requires a client certificate, and presents `SERVER_SPIFFE_CRT`.
async fn secure_backend(tag: &'static str) -> Running {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = Backend {
        tag,
        calls: Arc::clone(&calls),
        authority: Arc::default(),
        fail: AtomicU32::new(0),
        delay: Duration::ZERO,
    };
    let identity =
        Identity::from_pem(pki::SERVER_SPIFFE_CRT, pki::SERVER_SPIFFE_KEY).expect("identity");
    let tls = ServerTls::mtls(identity, pki::CA).expect("tls");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(service))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    Running {
        address,
        calls,
        authority: Arc::default(),
        _task: Abort(task),
    }
}

pub(super) fn instance(name: &str) -> tls_pb::CertificateProviderPluginInstance {
    let mut instance = tls_pb::CertificateProviderPluginInstance::new();
    instance.set_instance_name(name);
    instance
}

fn exactly(name: &str) -> matcher_pb::StringMatcher {
    let mut rule = matcher_pb::StringMatcher::new();
    rule.set_exact(name);
    rule
}

/// CA and client certificate from `files`, plus one accepted name.
fn context(name: &str) -> tls_pb::UpstreamTlsContext {
    let mut rules = tls_pb::CertificateValidationContext::new();
    rules.set_ca_certificate_provider_instance(instance("files"));
    rules.match_subject_alt_names_mut().push(exactly(name));
    let mut common = tls_pb::CommonTlsContext::new();
    common.set_tls_certificate_provider_instance(instance("files"));
    common.set_validation_context(rules);
    let mut context = tls_pb::UpstreamTlsContext::new();
    context.set_common_tls_context(common);
    context
}

fn socket(context: &tls_pb::UpstreamTlsContext) -> core_pb::TransportSocket {
    let mut socket = core_pb::TransportSocket::new();
    socket.set_name("envoy.transport_sockets.tls");
    socket.set_typed_config(any(
        "envoy.extensions.transport_sockets.tls.v3.UpstreamTlsContext",
        context,
    ));
    socket
}

fn secure_cluster(name: &str, context: &tls_pb::UpstreamTlsContext) -> Item {
    let mut cluster = eds_cluster(name);
    cluster.set_transport_socket(socket(context));
    item(Kind::Cluster, name, &cluster)
}

#[tokio::test]
async fn follows_a_cluster_into_and_out_of_tls() {
    let files = Files::new("switch").await;
    let plain = backend("plain").await;
    let secure = secure_backend("secure").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[plain.address]),
    ]);
    let channel = files.connect(&plane).await;
    assert_eq!(say(&channel).await.expect("plaintext"), "plain");

    // Both backends are listed, and only one of them can do the handshake.
    plane.set([
        secure_cluster("c", &context(pki::SERVER_SPIFFE_ID)),
        endpoints("c", &[secure.address]),
    ]);
    eventually(async || (say(&channel).await.ok()? == "secure").then_some(())).await;
    let before = plain.calls.load(Ordering::SeqCst);

    // The right CA is not enough when the certificate has another name.
    plane.set([secure_cluster("c", &context("spiffe://example.org/other"))]);
    let status = eventually(async || say(&channel).await.err()).await;
    assert!(
        matches!(status.code(), Code::Unavailable | Code::Unauthenticated),
        "{status}"
    );
    plane.set([secure_cluster("c", &context("localhost"))]);
    eventually(async || say(&channel).await.ok()).await;

    // Plaintext backends get nothing while the cluster wants TLS.
    plane.set([endpoints("c", &[plain.address])]);
    eventually(async || say(&channel).await.err()).await;
    assert_eq!(plain.calls.load(Ordering::SeqCst), before);
    plane.set([cluster("c")]);
    eventually(async || (say(&channel).await.ok()? == "plain").then_some(())).await;
}

#[tokio::test]
async fn sends_the_scheme_of_the_cluster() {
    let files = Files::new("streams").await;
    let secure = secure_backend("secure").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        secure_cluster("c", &context("localhost")),
        endpoints("c", &[secure.address]),
    ]);
    let channel = files.connect(&plane).await;
    let decision = channel
        .xds_route(UNARY, &mut Request::new(HelloRequest::new()))
        .expect("routed");
    assert_eq!(decision.channel.scheme(), "https");
    let mut replies = channel
        .server_streaming::<_, HelloReply>(SERVER, Request::new(HelloRequest::new()))
        .await
        .expect("stream")
        .into_inner();
    assert!(replies.message().await.expect("reply").is_some());
}

#[tokio::test]
async fn reads_rotated_certificates() {
    let files = Files::new("rotate").await;
    files.write("ca", "not a certificate").await;
    let secure = secure_backend("secure").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        secure_cluster("c", &context("localhost")),
        endpoints("c", &[secure.address]),
    ]);
    let channel = files.connect(&plane).await;
    let status = say(&channel).await.expect_err("no usable CA");
    assert_eq!(status.code(), Code::Unavailable, "{status}");
    files.write("ca", pki::CA).await;
    eventually(async || say(&channel).await.ok()).await;

    // A damaged file later on does not take away what already works.
    let security = security::parse(&socket(&context("localhost")), None).expect("valid");
    let bootstrap = files.bootstrap("unused:1");
    let tls = Arc::new(security).client_tls(&bootstrap).expect("tls");
    let dial = async || {
        let tcp = tokio::net::TcpStream::connect(secure.address)
            .await
            .expect("tcp");
        tls.connect(tcp).await
    };
    dial().await.expect("good files");
    files.write("key", "").await;
    dial().await.expect("previous files");
}

#[tokio::test]
async fn trusts_a_spiffe_bundle_map_over_the_ca_file() {
    let files = Files::new("bundles").await;
    let secure = secure_backend("secure").await;
    let config = |ca: Option<String>| {
        let json = serde_json::json!({
            "xds_servers": [{"server_uri": "a:1", "channel_creds": [{"type": "insecure"}]}],
            "certificate_providers": {"files": {"plugin_name": "file_watcher", "config": {
                "ca_certificate_file": ca,
                "spiffe_trust_bundle_map_file": files.path("bundles"),
                "certificate_file": files.path("cert"),
                "private_key_file": files.path("key"),
                "refresh_interval": "0s",
            }}},
        });
        let bootstrap = XdsBootstrap::from_json(&json.to_string()).expect("bootstrap");
        let security = security::parse(&socket(&context(pki::SERVER_SPIFFE_ID)), None);
        let security = Arc::new(security.expect("valid"));
        security.check(&bootstrap).expect("usable");
        security.client_tls(&bootstrap).expect("tls")
    };
    let dial = async |tls: &ClientTls| {
        let tcp = tokio::net::TcpStream::connect(secure.address).await;
        tls.connect(tcp.expect("tcp")).await.map(|_| ())
    };
    let tls = config(Some(files.path("ca")));
    // The CA file would do, but it is not a fallback.
    dial(&tls).await.expect_err("no bundle file");
    files.write("bundles", &bundles("other.example")).await;
    dial(&tls).await.expect_err("another trust domain");
    files.write("bundles", &bundles("example.org")).await;
    dial(&tls).await.expect("its own trust domain");
    dial(&config(None)).await.expect("without a CA file");
    files.write("bundles", "damaged").await;
    dial(&tls).await.expect("the last good map");
    files.write("bundles", &bundles("other.example")).await;
    dial(&tls).await.expect_err("another trust domain again");
}

/// The connection to the control plane reads the same kinds of files (A65).
#[tokio::test]
async fn reaches_the_control_plane_with_a_spiffe_bundle_map() {
    let files = Files::new("ads-bundles").await;
    files.write("bundles", "damaged").await;
    let secure = secure_backend("plane").await;
    let json = serde_json::json!({"xds_servers": [{
        "server_uri": format!("localhost:{}", secure.address.port()),
        "channel_creds": [{"type": "tls", "config": {
            "ca_certificate_file": files.path("ca"),
            "spiffe_trust_bundle_map_file": files.path("bundles"),
            "certificate_file": files.path("cert"),
            "private_key_file": files.path("key"),
        }}],
    }]});
    let bootstrap = XdsBootstrap::from_json(&json.to_string()).expect("bootstrap");
    let server = &bootstrap.servers_for("anything").expect("servers")[0];
    server.connect().await.expect_err("no usable bundles yet");
    files.write("bundles", &bundles("other.example")).await;
    server.connect().await.expect_err("another trust domain");
    files.write("bundles", &bundles("example.org")).await;
    server.connect().await.expect("its own trust domain");
    files.write("bundles", "damaged").await;
    server.connect().await.expect("the last good map");
}

#[test]
fn rejects_tls_settings_it_cannot_honor() {
    type Change = fn(&mut tls_pb::UpstreamTlsContext);
    fn rules(
        context: &mut tls_pb::UpstreamTlsContext,
    ) -> &mut tls_pb::CertificateValidationContext {
        context
            .common_tls_context_mut()
            .0
            .validation_context_mut()
            .0
    }
    let cases: [(&str, Change); 7] = [
        ("root certificates", |context| {
            *rules(context) = tls_pb::CertificateValidationContext::new();
        }),
        ("verify_certificate_hash", |context| {
            rules(context).verify_certificate_hash_mut().push("00");
        }),
        ("both set", |context| {
            let mut rule = tls_pb::SubjectAltNameMatcher::new();
            rule.set_san_type(tls_pb::subject_alt_name_matcher::SanType::Dns);
            rule.set_matcher(exactly("a"));
            rules(context)
                .match_typed_subject_alt_names_mut()
                .push(rule);
        }),
        ("system_root_certs needs", |context| {
            *rules(context) = tls_pb::CertificateValidationContext::new();
            rules(context).set_system_root_certs(
                tls_pb::certificate_validation_context::SystemRootCerts::new(),
            );
        }),
        ("needs an sni", |context| {
            *rules(context) = tls_pb::CertificateValidationContext::new();
            rules(context).set_ca_certificate_provider_instance(instance("files"));
            context.set_auto_sni_san_validation(true);
        }),
        ("not a DNS name", |context| context.set_sni("10.0.0.1")),
        ("tls_params", |context| {
            context
                .common_tls_context_mut()
                .set_tls_params(tls_pb::TlsParameters::new());
        }),
    ];
    for (want, change) in cases {
        let mut bad = context("a");
        change(&mut bad);
        let error = security::parse(&socket(&bad), None).expect_err(want);
        assert!(error.contains(want), "{want}: {error}");
    }
    // `auto_host_sni` reads the name of a LOGICAL_DNS cluster.
    let mut named = context("a");
    named.set_auto_host_sni(true);
    named.set_auto_sni_san_validation(true);
    let by_host = security::parse(&socket(&named), Some("db.example")).expect("valid");
    named.set_auto_host_sni(false);
    named.set_sni("db.example");
    let by_name = security::parse(&socket(&named), None).expect("valid");
    assert_eq!(by_host, by_name);
}

#[tokio::test]
async fn rejects_a_provider_the_bootstrap_does_not_have() {
    let files = Files::new("missing").await;
    let plane = ControlPlane::start().await;
    let mut unknown = context("a");
    unknown
        .common_tls_context_mut()
        .validation_context_mut()
        .set_ca_certificate_provider_instance(instance("other"));
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        secure_cluster("c", &unknown),
        endpoints("c", &["127.0.0.1:1".parse().expect("address")]),
    ]);
    let channel = files.connect(&plane).await;
    let error = plane.rejection(Kind::Cluster).await;
    assert!(error.contains("\"other\""), "{error}");
    let status = say(&channel).await.expect_err("rejected cluster");
    assert_eq!(status.code(), Code::Unavailable);
}
