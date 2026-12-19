//! Client-side health checking gates LB readiness (A17, CH-05).
//!
//! Backends serve Greeter plus a controllable health service; a TXT
//! service config opts the channel into `healthCheckConfig` with
//! `round_robin` (or the default `pick_first`). Unhealthy backends
//! leave rotation within one Watch update and rejoin on recovery;
//! backends without a health service stay healthy (UNIMPLEMENTED);
//! the channel switch disables gating when set false.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{ServerGuard, reply, req};
use pbrs_grpc::health::{HealthReporter, service};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::resolver::{DnsConfig, DnsLookup, ResolverConfig, TxtLookup};
use pbrs_grpc::{Channel, ChannelConfig, Endpoint, Request, Response, Router, Status};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;

struct Tagged {
    tag: &'static str,
    unaries: Arc<AtomicUsize>,
}

impl Greeter for Tagged {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.unaries.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(reply(format!(
            "{}:{}",
            self.tag,
            request.get_ref().name()
        ))))
    }
}

/// A backend serving Greeter plus a controllable health service.
async fn serve_healthy(
    tag: &'static str,
) -> (SocketAddr, Arc<AtomicUsize>, HealthReporter, ServerGuard) {
    let (svc, reporter) = service();
    let unaries = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&unaries);
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let handle = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(Tagged {
                tag,
                unaries: worker,
            }))
            .add_service(svc)
            .serve_listener(listener)
            .await
            .ok();
    });
    (addr, unaries, reporter, ServerGuard(handle))
}

/// A backend serving Greeter with no health service at all.
async fn serve_no_health(tag: &'static str) -> (SocketAddr, Arc<AtomicUsize>, ServerGuard) {
    let unaries = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&unaries);
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let handle = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(Tagged {
                tag,
                unaries: worker,
            }))
            .serve_listener(listener)
            .await
            .ok();
    });
    (addr, unaries, ServerGuard(handle))
}

/// One fixed DNS answer, repeated on every refresh.
struct FixedAddrs(Vec<SocketAddr>);

impl DnsLookup for FixedAddrs {
    fn lookup(
        &self,
        _host: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, io::Error>> + Send + '_>> {
        let addrs = self.0.clone();
        Box::pin(async move { Ok(addrs) })
    }
}

/// One TXT document, served on every fetch.
struct FixedTxt(&'static str);

impl TxtLookup for FixedTxt {
    fn fetch_txt(
        &self,
        _name: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, io::Error>> + Send + '_>> {
        let doc = self.0.to_owned();
        Box::pin(async move { Ok(vec![doc]) })
    }
}

fn fast_bounds() -> DnsConfig {
    DnsConfig::new(
        Duration::from_millis(50),
        Duration::from_secs(1),
        Duration::from_millis(100),
        Duration::from_millis(50),
        Duration::from_millis(200),
        Duration::from_secs(1),
    )
    .expect("bounds")
}

const RR_HEALTH_DOC: &str =
    r#"{"loadBalancingConfig": [{"round_robin": {}}], "healthCheckConfig": {}}"#;
const PF_HEALTH_DOC: &str = r#"{"healthCheckConfig": {}}"#;

async fn health_channel(addrs: Vec<SocketAddr>, doc: &'static str, host: &str) -> Channel {
    let dns = Arc::new(FixedAddrs(addrs));
    let txt = Arc::new(FixedTxt(doc));
    let config = ResolverConfig::with_dns_provider(fast_bounds(), dns).with_txt_provider(txt);
    Channel::connect_uri(&format!("dns:///{host}:443"), config)
        .await
        .expect("channel")
}

async fn unary_tag(client: &GreeterClient) -> String {
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary")
        .into_inner()
        .message()
        .to_string()
}

/// Loop RPCs until `want` consecutive tags equal `tag`, or time out.
async fn until_consecutive(client: &GreeterClient, tag: &str, want: usize, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut consecutive = 0;
    while consecutive < want {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what}: still flipping after 10s"
        );
        if unary_tag(client).await == tag {
            consecutive += 1;
        } else {
            consecutive = 0;
        }
    }
}

#[tokio::test]
async fn unhealthy_backend_leaves_rotation_within_one_update() {
    let (addr_a, _unaries_a, _reporter_a, _guard_a) = serve_healthy("A").await;
    let (addr_b, unaries_b, reporter_b, _guard_b) = serve_healthy("B").await;
    let channel = health_channel(vec![addr_a, addr_b], RR_HEALTH_DOC, "hc.invalid").await;
    let client = GreeterClient::new(channel);

    // Both serve in rotation while healthy.
    let mut tags = Vec::new();
    for _ in 0..4 {
        tags.push(unary_tag(&client).await);
    }
    assert_eq!(tags, vec!["A:ada", "B:ada", "A:ada", "B:ada"]);

    // Flip B unhealthy: one streamed Watch update converges rotation
    // to A-only — far under any retry/backoff timescale — then B's
    // counter freezes: no stale routes after the update applies.
    reporter_b.set_not_serving("");
    let start = tokio::time::Instant::now();
    until_consecutive(&client, "A:ada", 6, "B leaves rotation").await;
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "converged in {:?}, want one update",
        start.elapsed()
    );
    let frozen_b = unaries_b.load(Ordering::SeqCst);
    for _ in 0..20 {
        assert_eq!(unary_tag(&client).await, "A:ada");
    }
    assert_eq!(unaries_b.load(Ordering::SeqCst), frozen_b);
}

#[tokio::test]
async fn recovered_backend_rejoins_rotation() {
    let (addr_a, _unaries_a, _reporter_a, _guard_a) = serve_healthy("A").await;
    let (addr_b, _unaries_b, reporter_b, _guard_b) = serve_healthy("B").await;
    let channel = health_channel(vec![addr_a, addr_b], RR_HEALTH_DOC, "hc.invalid").await;
    let client = GreeterClient::new(channel);

    reporter_b.set_not_serving("");
    until_consecutive(&client, "A:ada", 6, "B leaves rotation").await;

    // Recovery rejoins within one update: B serves again promptly.
    reporter_b.set_serving("");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut rejoined = false;
    while tokio::time::Instant::now() < deadline {
        if unary_tag(&client).await == "B:ada" {
            rejoined = true;
            break;
        }
    }
    assert!(rejoined, "B rejoins rotation on recovery");
}

// Channelz is process-wide. The listener port identifies this test's channel
// even when parallel tests share the same resolver target.
async fn assert_watch_fallbacks(peer: SocketAddr, expected: usize) {
    use pbrs_grpc::channelz::{Channelz, ChannelzService, GetTopChannelsRequest, Severity};

    let response = ChannelzService::shared_global()
        .get_top_channels(Request::new(GetTopChannelsRequest::new()))
        .await
        .expect("query channels");
    let target = peer.to_string();
    let channel = response
        .get_ref()
        .channel()
        .iter()
        .find(|channel| {
            channel
                .subchannel_ref()
                .iter()
                .any(|reference| reference.name().to_str().unwrap() == target)
        })
        .expect("channel for listener");
    let events: Vec<_> = channel
        .data()
        .trace()
        .events()
        .iter()
        .filter(|event| {
            event
                .description()
                .to_str()
                .unwrap()
                .contains("UNIMPLEMENTED")
        })
        .collect();
    assert_eq!(events.len(), expected);
    for event in events {
        assert_eq!(event.severity(), Severity::CtError);
        assert_eq!(
            event.description().to_str().unwrap(),
            "Health Watch returned UNIMPLEMENTED. Disabling health checks for this connection."
        );
    }
}

// The current-thread runtime also polls the Watch task under this subscriber.
struct ChannelErrors(Arc<AtomicUsize>);

impl tracing::Subscriber for ChannelErrors {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_event()
            && *metadata.level() == tracing::Level::ERROR
            && metadata.fields().field("channel_id").is_some()
    }
    fn event(&self, _: &tracing::Event<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[tokio::test]
async fn reused_connections_own_one_watch_per_backend() {
    let docs = [
        PF_HEALTH_DOC,
        RR_HEALTH_DOC,
        r#"{"loadBalancingConfig":[{"least_request":{}}],"healthCheckConfig":{}}"#,
        r#"{"loadBalancingConfig":[{"weighted_round_robin":{}}],"healthCheckConfig":{}}"#,
        r#"{"loadBalancingConfig":[{"outlier_detection":{"childPolicy":[{"round_robin":{}}]}}],"healthCheckConfig":{}}"#,
        r#"{"loadBalancingConfig":[{"random_subsetting_experimental":{"subsetSize":1,"childPolicy":[{"round_robin":{}}]}}],"healthCheckConfig":{}}"#,
        r#"{"loadBalancingConfig":[{"priority":{"children":{"p":{"config":[{"round_robin":{}}]}},"priorities":["p"]}}],"healthCheckConfig":{}}"#,
        r#"{"loadBalancingConfig":[{"ring_hash":{"requestHashHeader":"x-session"}}],"healthCheckConfig":{}}"#,
    ];
    for doc in docs {
        let (addr, calls, reporter, _server) = serve_healthy("ready").await;
        let channel = health_channel(vec![addr], doc, "reused.invalid").await;
        let client = GreeterClient::new(channel);
        tokio::time::timeout(Duration::from_secs(5), async {
            for _ in 0..8 {
                assert_eq!(unary_tag(&client).await, "ready:ada");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("blocked waiting for Health/Watch with {doc}"));
        assert_eq!(reporter.watchers(), 1, "after eight requests with {doc}");
        let (left, right) = tokio::join!(unary_tag(&client), unary_tag(&client));
        assert_eq!(left, "ready:ada");
        assert_eq!(right, "ready:ada");
        assert_eq!(calls.load(Ordering::SeqCst), 10);
        assert_eq!(reporter.watchers(), 1, "document {doc}");
        drop(client);
        tokio::time::timeout(Duration::from_secs(5), async {
            while reporter.watchers() != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("client shutdown releases the server watch");
    }
}

#[tokio::test]
async fn pick_first_disables_unimplemented_watch_until_redial() {
    let errors = Arc::new(AtomicUsize::new(0));
    let _guard = tracing::subscriber::set_default(ChannelErrors(Arc::clone(&errors)));
    let (addr, calls, _server) = serve_no_health("ready").await;
    let channel = health_channel(vec![addr], PF_HEALTH_DOC, "disabled.invalid").await;
    let client = GreeterClient::new(channel);
    for _ in 0..8 {
        assert_eq!(unary_tag(&client).await, "ready:ada");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert_eq!(errors.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn cancelled_watch_never_admits_an_unchecked_backend() {
    use pbrs_grpc::health::{Health, HealthCheckRequest, HealthCheckResponse, HealthServer};

    struct CancelledWatch;
    impl Health for CancelledWatch {
        async fn watch(
            &self,
            _: Request<HealthCheckRequest>,
        ) -> Result<Response<pbrs_grpc::Streaming<HealthCheckResponse>>, Status> {
            Err(Status::cancelled())
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let unaries = Arc::new(AtomicUsize::new(0));
    let router = Router::new()
        .add_service(GreeterServer::new(Tagged {
            tag: "unchecked",
            unaries: unaries.clone(),
        }))
        .add_service(HealthServer::new(CancelledWatch));
    let _server = ServerGuard(tokio::spawn(async move {
        router.serve_listener(listener).await.ok();
    }));
    let channel = health_channel(vec![addr], RR_HEALTH_DOC, "cancelled.invalid").await;
    let client = GreeterClient::new(channel);
    let error = client
        .say_hello(Request::new(req("ada")))
        .await
        .unwrap_err();
    assert_eq!(error.code(), pbrs_grpc::Code::Unavailable);
    assert_eq!(unaries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn backend_without_health_service_stays_healthy() {
    // Exercise both ways of opting into Watch with one scoped subscriber.
    let errors = Arc::new(AtomicUsize::new(0));
    let _guard = tracing::subscriber::set_default(ChannelErrors(Arc::clone(&errors)));
    let (addr_a, unaries_a, _guard_a) = serve_no_health("A").await;
    let (addr_b, unaries_b, _reporter_b, _guard_b) = serve_healthy("B").await;
    let channel = health_channel(vec![addr_a, addr_b], RR_HEALTH_DOC, "hc.invalid").await;
    let client = GreeterClient::new(channel);

    // UNIMPLEMENTED Watch disables checking per backend: A keeps its
    // rotation share instead of gating out.
    for _ in 0..20 {
        unary_tag(&client).await;
    }
    assert_eq!(unaries_a.load(Ordering::SeqCst), 10);
    assert_eq!(unaries_b.load(Ordering::SeqCst), 10);
    assert_watch_fallbacks(addr_a, 1).await;
    assert_eq!(errors.swap(0, Ordering::Relaxed), 1);

    // Distinct endpoints can share a socket address. Each has its own
    // connection and Watch, so both fallbacks should be visible.
    let (addr, _, _server) = serve_no_health("A").await;
    let endpoints = ["first", "second"]
        .map(|alias| Endpoint::from_shared(format!("http://{addr}/{alias}")).unwrap());
    let channel = Endpoint::balance_list(endpoints, ChannelConfig::new().health_checking(true))
        .await
        .unwrap()
        .service_config(r#"{"healthCheckConfig":{"serviceName":"private-service"}}"#)
        .unwrap();
    let client = GreeterClient::new(channel);
    for _ in 0..8 {
        assert_eq!(unary_tag(&client).await, "A:ada");
    }
    assert_watch_fallbacks(addr, 2).await;
    assert_eq!(errors.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn pick_first_unhealthy_fails_over_and_sticks() {
    let (addr_a, _unaries_a, reporter_a, _guard_a) = serve_healthy("A").await;
    let (addr_b, unaries_b, _reporter_b, _guard_b) = serve_healthy("B").await;
    let channel = health_channel(vec![addr_a, addr_b], PF_HEALTH_DOC, "hc.invalid").await;
    let client = GreeterClient::new(channel);

    // Sticks to A while healthy.
    for _ in 0..3 {
        assert_eq!(unary_tag(&client).await, "A:ada");
    }
    // A unhealthy fails over to B like a failed dial.
    reporter_a.set_not_serving("");
    until_consecutive(&client, "B:ada", 6, "fail over to B").await;
    // Sticks to B: no flap-back even after A recovers.
    reporter_a.set_serving("");
    for _ in 0..6 {
        assert_eq!(unary_tag(&client).await, "B:ada");
    }
    assert!(unaries_b.load(Ordering::SeqCst) >= 12);
}

#[tokio::test]
async fn oversized_watch_request_fails_before_dial_even_when_waiting_for_ready() {
    let (addr, unaries, _server) = serve_no_health("unchecked").await;
    // The generated HelloRequest fits, the named HealthCheckRequest does not.
    let config = ChannelConfig::new().max_encoding_message_size(8);
    let resolved = Channel::connect_uri_with(
        &format!("ipv4:{addr}"),
        config,
        ResolverConfig::static_only(),
    )
    .await
    .unwrap();
    let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
    let balanced = Endpoint::balance_list([endpoint], config).await.unwrap();

    for channel in [resolved, balanced] {
        let channel = channel
            .service_config(r#"{"healthCheckConfig":{"serviceName":"helloworld.Greeter"}}"#)
            .unwrap();
        let client = GreeterClient::new(channel.clone());
        for wait in [false, true] {
            let mut request = Request::new(req("ada"));
            request.set_wait_for_ready(wait);
            request.set_timeout(Duration::from_secs(1));
            let status = client.say_hello(request).await.unwrap_err();
            assert_eq!(status.code(), pbrs_grpc::Code::ResourceExhausted);
        }
        assert!(!channel.connected());
    }
    assert_eq!(unaries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn health_switch_off_disables_gating() {
    let (addr_a, _unaries_a, _guard_a) = serve_no_health("A").await;
    let (addr_b, unaries_b, reporter_b, _guard_b) = serve_healthy("B").await;
    let dns = Arc::new(FixedAddrs(vec![addr_a, addr_b]));
    let txt = Arc::new(FixedTxt(RR_HEALTH_DOC));
    let config = ResolverConfig::with_dns_provider(fast_bounds(), dns).with_txt_provider(txt);
    let channel = Channel::connect_uri_with(
        "dns:///hc.invalid:443",
        ChannelConfig::new().health_checking(false),
        config,
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel);

    // The document opts in but the switch is off: B keeps serving
    // despite reporting NOT_SERVING.
    reporter_b.set_not_serving("");
    for _ in 0..20 {
        unary_tag(&client).await;
    }
    assert_eq!(unaries_b.load(Ordering::SeqCst), 10);
    assert_watch_fallbacks(addr_a, 0).await;
}
