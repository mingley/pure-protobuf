//! Resolver targets, refresh timelines, and URI channels (CH-02).
//!
//! Every scheme parses and dials; DNS refresh follows the contracted
//! t0–t7 timelines under a fake provider and paused clock; resolver
//! updates publish without blocking picks.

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

use common::{Echo, ServerGuard, greeter_client, reply, req};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::lb::PickFirst;
use pbrs_grpc::resolver::{
    BuiltResolver, DnsConfig, DnsLookup, Resolution, ResolvedAddress, ResolverConfig, TxtLookup,
    parse_target_uri, resolver_for,
};
use pbrs_grpc::{
    Channel, ChannelConfig, ClientTls, Code, Endpoint, Request, Response, ServerTls, Status,
    Streaming,
};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

const CA: &str = include_str!("tls_data/ca.crt");
const SERVER_CERT: &str = include_str!("tls_data/server.crt");
const SERVER_KEY: &str = include_str!("tls_data/server.key");

fn socket(ip: &str, port: u16) -> SocketAddr {
    format!("{ip}:{port}").parse().expect("addr")
}

/// One scripted lookup outcome.
#[derive(Clone)]
enum Step {
    Addrs(Vec<SocketAddr>),
    Fail,
}

/// Fake DNS: replays `steps`, repeating the last one forever.
struct Script {
    steps: tokio::sync::Mutex<Vec<Step>>,
    calls: AtomicUsize,
}

impl Script {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: tokio::sync::Mutex::new(steps),
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DnsLookup for Script {
    fn lookup(
        &self,
        _host: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, io::Error>> + Send + '_>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut steps = self.steps.lock().await;
            let step = if steps.len() > 1 {
                steps.remove(0)
            } else {
                steps.first().cloned().unwrap_or(Step::Fail)
            };
            match step {
                Step::Addrs(addrs) => Ok(addrs),
                Step::Fail => Err(io::Error::other("scripted failure")),
            }
        })
    }
}

fn dns_config() -> DnsConfig {
    DnsConfig::new(
        Duration::from_secs(1),
        Duration::from_secs(30),
        Duration::from_secs(5),
        Duration::from_millis(100),
        Duration::from_secs(5),
        Duration::from_secs(60),
    )
    .expect("bounds")
}

fn dns_target() -> pbrs_grpc::resolver::ParsedTarget {
    parse_target_uri("dns:///t0.invalid:443").expect("target")
}

/// Advance paused time until `rx` publishes `want`, or panic.
async fn wait_generation(rx: &mut tokio::sync::watch::Receiver<Arc<Resolution>>, want: u64) {
    for _ in 0..200 {
        if rx.borrow().generation() == want {
            rx.mark_changed();
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!(
        "generation {want} never published (stuck at {})",
        rx.borrow().generation()
    );
}

#[test]
fn every_scheme_parses_and_builds() {
    for uri in [
        "passthrough:///127.0.0.1:1",
        "ipv4:127.0.0.1:1,10.0.0.1:2",
        "ipv6:[::1]:1",
        "unix:/tmp/pbrs-x.sock",
        "unix-abstract:pbrs-x",
    ] {
        parse_target_uri(uri).expect(uri);
    }
}

#[tokio::test]
async fn static_schemes_resolve_without_dns() {
    let config = ResolverConfig::static_only();
    for (uri, want) in [
        (
            "ipv4:127.0.0.1:1,10.0.0.1:2",
            vec!["127.0.0.1:1", "10.0.0.1:2"],
        ),
        ("ipv6:[::1]:1", vec!["[::1]:1"]),
    ] {
        let target = parse_target_uri(uri).expect(uri);
        let built = resolver_for(&target, &config).await.expect(uri);
        let got: Vec<String> = built
            .initial
            .addresses()
            .iter()
            .map(|a| match a {
                ResolvedAddress::Tcp(sock) => sock.to_string(),
                _ => panic!("tcp expected"),
            })
            .collect();
        assert_eq!(got, want);
    }
    let target = parse_target_uri("unix:/tmp/pbrs-x.sock").expect("unix");
    let built = resolver_for(&target, &config).await.expect("unix");
    assert!(matches!(
        built.initial.addresses(),
        [ResolvedAddress::Unix(_)]
    ));
}

#[tokio::test]
async fn dns_literal_needs_no_lookup_and_no_bounds() {
    let script = Arc::new(Script::new(vec![Step::Fail]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script.clone());
    // Even with failing DNS, a literal resolves statically.
    let target = parse_target_uri("dns:///127.0.0.1:443").expect("target");
    let built = resolver_for(&target, &config).await.expect("literal");
    assert_eq!(
        built.initial.addresses(),
        &[ResolvedAddress::Tcp(socket("127.0.0.1", 443))]
    );
    assert_eq!(script.calls(), 0);
    // ... and without any DNS bounds at all.
    let target = parse_target_uri("dns:///127.0.0.1:443").expect("target");
    let built = resolver_for(&target, &ResolverConfig::static_only())
        .await
        .expect("literal without bounds");
    assert!(!built.initial.is_empty());
}

#[tokio::test]
async fn dns_hostname_needs_bounds() {
    let err = resolver_for(&dns_target(), &ResolverConfig::static_only())
        .await
        .expect_err("dns without bounds is rejected");
    assert!(err.message().contains("DnsConfig"));
}

#[test]
fn invalid_targets_fail_fast() {
    for uri in [
        "example.com:443",
        "grpc://example.com:443",
        "xds:///cluster",
        "dns:///example.com",
        "ipv4:not-an-ip",
        "ipv6:127.0.0.1:80",
        "unix:",
    ] {
        assert!(parse_target_uri(uri).is_err(), "{uri}");
    }
}

/// t0: A (IPv4) + B (IPv6) arrive in resolver order.
#[tokio::test(start_paused = true)]
async fn timeline_initial_snapshot_keeps_order() {
    let script = Arc::new(Script::new(vec![Step::Addrs(vec![
        socket("10.0.0.1", 443),
        socket("[2001:db8::1]", 443),
    ])]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script);
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    assert_eq!(
        built.initial.addresses(),
        &[
            ResolvedAddress::Tcp(socket("10.0.0.1", 443)),
            ResolvedAddress::Tcp(socket("[2001:db8::1]", 443)),
        ]
    );
    assert_eq!(built.initial.generation(), 0);
}

/// t1: a repeated identical answer (even with duplicates) republishes nothing.
#[tokio::test(start_paused = true)]
async fn timeline_identical_answer_keeps_generation() {
    let addrs = vec![socket("10.0.0.1", 443), socket("10.0.0.1", 443)];
    let script = Arc::new(Script::new(vec![
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
        Step::Addrs(addrs),
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
    ]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script);
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    assert_eq!(built.initial.addresses().len(), 1);
    let rx = built.watch.clone();
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(rx.borrow().generation(), 0);
    assert!(!rx.has_changed().expect("watch"));
}

/// t2+t3: failures serve stale inside the budget, then publish empty.
#[tokio::test(start_paused = true)]
async fn timeline_failure_stale_then_empty() {
    let script = Arc::new(Script::new(vec![
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
        Step::Fail,
    ]));
    let config = ResolverConfig::with_dns_provider(
        DnsConfig::new(
            Duration::from_secs(1),
            Duration::from_secs(30),
            Duration::from_secs(5),
            Duration::from_millis(100),
            Duration::from_secs(5),
            Duration::from_secs(10),
        )
        .expect("bounds"),
        script,
    );
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    let mut rx = built.watch.clone();
    // t2: 8s in, still inside valid_until(5s) + max_stale(10s): stale served.
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(rx.borrow().generation(), 0);
    assert!(!rx.borrow().is_empty());
    // t3: past 15s: authoritative empty at a new generation.
    wait_generation(&mut rx, 1).await;
    assert!(rx.borrow().is_empty());
}

/// t4: a successful empty answer stops new picks immediately.
#[tokio::test(start_paused = true)]
async fn timeline_empty_answer_is_authoritative() {
    let script = Arc::new(Script::new(vec![
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
        Step::Addrs(vec![]),
    ]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script);
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    let mut rx = built.watch.clone();
    wait_generation(&mut rx, 1).await;
    assert!(rx.borrow().is_empty());
}

/// t5: B returns while A is gone; a changed port is a new endpoint.
#[tokio::test(start_paused = true)]
async fn timeline_updates_replace_and_reorder() {
    let script = Arc::new(Script::new(vec![
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
        Step::Addrs(vec![socket("10.0.0.2", 443), socket("10.0.0.1", 444)]),
    ]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script);
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    let mut rx = built.watch.clone();
    wait_generation(&mut rx, 1).await;
    assert_eq!(
        rx.borrow().addresses(),
        &[
            ResolvedAddress::Tcp(socket("10.0.0.2", 443)),
            ResolvedAddress::Tcp(socket("10.0.0.1", 444)),
        ]
    );
}

/// t6+t7: dropping the resolver stops lookups; nothing lingers.
#[tokio::test(start_paused = true)]
async fn timeline_drop_cancels_refresh() {
    let script = Arc::new(Script::new(vec![Step::Addrs(vec![socket(
        "10.0.0.1", 443,
    )])]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script.clone());
    let built: BuiltResolver = resolver_for(&dns_target(), &config).await.expect("dns");
    assert_eq!(script.calls(), 1);
    drop(built);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(script.calls(), 1);
}

/// Picks borrow the current snapshot without awaiting while updates flow.
#[tokio::test(start_paused = true)]
async fn updates_do_not_block_picks() {
    let script = Arc::new(Script::new(vec![
        Step::Addrs(vec![socket("10.0.0.1", 443)]),
        Step::Addrs(vec![socket("10.0.0.2", 443)]),
        Step::Addrs(vec![socket("10.0.0.3", 443)]),
        Step::Addrs(vec![socket("10.0.0.4", 443)]),
    ]));
    let config = ResolverConfig::with_dns_provider(dns_config(), script);
    let built = resolver_for(&dns_target(), &config).await.expect("dns");
    let rx = built.watch.clone();
    let picks = tokio::spawn(async move {
        let mut n = 0u64;
        for _ in 0..50_000 {
            let snapshot = rx.borrow().clone();
            assert!(!snapshot.addresses().is_empty());
            n += 1;
            if n % 10_000 == 0 {
                tokio::task::yield_now().await;
            }
        }
        n
    });
    let mut rx = built.watch.clone();
    wait_generation(&mut rx, 3).await;
    assert_eq!(picks.await.expect("picks"), 50_000);
    assert_eq!(rx.borrow().generation(), 3);
}

async fn bind() -> (SocketAddr, TcpListener) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    (addr, listener)
}

async fn say_hello(channel: Channel) -> String {
    GreeterClient::new(channel)
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary")
        .into_inner()
        .message()
        .to_string()
}

#[tokio::test]
async fn uri_channels_dial_each_scheme() {
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_listener(listener).await.ok();
    });
    let _guard = ServerGuard(handle);
    let port = addr.port();

    for uri in [
        format!("dns:///127.0.0.1:{port}"),
        format!("passthrough:///127.0.0.1:{port}"),
        format!("ipv4:127.0.0.1:{port}"),
    ] {
        let channel = Channel::connect_uri(&uri, ResolverConfig::static_only())
            .await
            .expect(&uri);
        assert_eq!(say_hello(channel).await, "ada");
    }
    // dns: with explicit bounds also dials (and would refresh behind it).
    let channel = Channel::connect_uri(
        &format!("dns:///127.0.0.1:{port}"),
        ResolverConfig::with_dns(dns_config()),
    )
    .await
    .expect("dns with bounds");
    assert_eq!(say_hello(channel).await, "ada");

    // Plain host:port is not a URI.
    let err = Channel::connect_uri("127.0.0.1:1", ResolverConfig::static_only())
        .await
        .expect_err("host:port rejected");
    assert!(err.message().contains("host:port"));
    // ... and still works on the classic path, exactly as before.
    let classic = greeter_client(addr).await;
    assert_eq!(
        classic
            .say_hello(Request::new(req("ada")))
            .await
            .expect("classic")
            .into_inner()
            .message(),
        "ada"
    );
}

#[tokio::test]
async fn tls_uri_verifies_the_configured_name() {
    let tls =
        ServerTls::new(pbrs_grpc::Identity::from_pem(SERVER_CERT, SERVER_KEY).expect("identity"))
            .expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    // The dial address is an IP; verification still uses "localhost".
    let channel = Channel::connect_tls_uri(
        &format!("dns:///127.0.0.1:{}", addr.port()),
        ClientTls::ca("localhost", CA).expect("client tls"),
        ResolverConfig::static_only(),
    )
    .await
    .expect("tls uri");
    assert_eq!(say_hello(channel).await, "ada");
}

#[cfg(unix)]
#[tokio::test]
async fn unix_uri_dials_a_socket_path() {
    let path = std::env::temp_dir().join(format!("pbrs-resolver-{}.sock", std::process::id()));
    std::fs::remove_file(&path).ok();
    let socket = std::os::unix::net::UnixListener::bind(&path).expect("bind");
    socket.set_nonblocking(true).expect("nonblocking");
    let listener = tokio::net::UnixListener::from_std(socket).expect("tokio");
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let channel = Channel::connect_uri(
        &format!("unix:{}", path.display()),
        ResolverConfig::static_only(),
    )
    .await
    .expect("unix uri");
    assert_eq!(say_hello(channel).await, "ada");
    // TLS over Unix is rejected up front, not on first RPC.
    let err = Channel::connect_tls_uri(
        &format!("unix:{}", path.display()),
        ClientTls::ca("localhost", CA).expect("client tls"),
        ResolverConfig::static_only(),
    )
    .await
    .expect_err("tls over unix rejected");
    assert!(err.message().contains("Unix socket"));
    std::fs::remove_file(&path).ok();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn unix_abstract_uri_dials_on_linux() {
    use std::os::unix::ffi::OsStrExt as _;

    // tokio has no abstract-namespace constructor; socket2 builds one
    // from a leading-NUL path instead.
    let name = format!("pbrs-resolver-{}", std::process::id());
    let mut raw = Vec::with_capacity(name.len() + 1);
    raw.push(0u8);
    raw.extend_from_slice(name.as_bytes());
    let sock = socket2::SockAddr::unix(std::path::Path::new(std::ffi::OsStr::from_bytes(&raw)))
        .expect("abstract sockaddr");
    let socket =
        socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None).expect("socket");
    socket.bind(&sock).expect("bind");
    socket.listen(128).expect("listen");
    let std_listener: std::os::unix::net::UnixListener = socket.into();
    std_listener.set_nonblocking(true).expect("nonblocking");
    let listener = tokio::net::UnixListener::from_std(std_listener).expect("from_std");
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let channel = Channel::connect_uri(
        &format!("unix-abstract:{name}"),
        ResolverConfig::static_only(),
    )
    .await
    .expect("abstract uri");
    assert_eq!(say_hello(channel).await, "ada");
}

/// Named Greeter: replies carry the server tag, unaries counted.
#[derive(Clone)]
struct Named {
    tag: &'static str,
    unaries: Arc<AtomicUsize>,
    second_item: Option<tokio::sync::watch::Receiver<bool>>,
}

impl Greeter for Named {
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

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        // The drain fixture keeps the second item pending until it observes
        // a new pick on B; elapsed time alone cannot establish that ordering.
        let (tx, stream) = Streaming::channel(4);
        let name = request.get_ref().name().to_string();
        let tag = self.tag;
        let second_item = self.second_item.clone();
        drop(tokio::spawn(async move {
            let _ = tx.send(reply(format!("{tag}:1:{name}"))).await;
            if let Some(mut release) = second_item {
                if release.wait_for(|ready| *ready).await.is_err() {
                    return;
                }
            }
            let _ = tx.send(reply(format!("{tag}:2:{name}"))).await;
        }));
        Ok(Response::new(stream))
    }
}

async fn serve_named(tag: &'static str) -> (SocketAddr, Arc<AtomicUsize>, ServerGuard) {
    serve_named_with_second_item(tag, None).await
}

async fn serve_named_with_second_item(
    tag: &'static str,
    second_item: Option<tokio::sync::watch::Receiver<bool>>,
) -> (SocketAddr, Arc<AtomicUsize>, ServerGuard) {
    let unaries = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&unaries);
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Named {
            tag,
            unaries: worker,
            second_item,
        })
        .serve_listener(listener)
        .await
        .ok();
    });
    (addr, unaries, ServerGuard(handle))
}

async fn unary_tag_is(client: &GreeterClient, want: &str) {
    assert_eq!(
        client
            .say_hello(Request::new(req("ada")))
            .await
            .expect("unary")
            .into_inner()
            .message(),
        want
    );
}

#[tokio::test]
async fn pick_first_sticks_then_fails_over() {
    let (addr_a, unaries_a, guard_a) = serve_named("A").await;
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let channel = Channel::connect_uri(
        &format!(
            "ipv4:{}:{},{}:{}",
            addr_a.ip(),
            addr_a.port(),
            addr_b.ip(),
            addr_b.port()
        ),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel);

    // Stickiness: every call lands on A.
    for _ in 0..5 {
        unary_tag_is(&client, "A:ada").await;
    }
    assert_eq!(unaries_a.load(Ordering::SeqCst), 5);
    assert_eq!(unaries_b.load(Ordering::SeqCst), 0);

    // Kill A: calls fail over to B (the abort lands asynchronously,
    // so early calls may still serve from A or error once).
    drop(guard_a);
    let mut failed_over = false;
    for _ in 0..20 {
        match client.say_hello(Request::new(req("ada"))).await {
            Ok(response) => {
                if response.into_inner().message() == "B:ada" {
                    failed_over = true;
                    break;
                }
            }
            Err(status) => assert_eq!(status.code(), Code::Unavailable),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(failed_over);
    for _ in 0..3 {
        unary_tag_is(&client, "B:ada").await;
    }

    // Rebind A's port: pick_first stays on B (no flap-back).
    let unaries_a2 = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&unaries_a2);
    let listener = TcpListener::bind(addr_a).await.expect("rebind");
    let handle = tokio::spawn(async move {
        GreeterServer::new(Named {
            tag: "A",
            unaries: worker,
            second_item: None,
        })
        .serve_listener(listener)
        .await
        .ok();
    });
    let _guard_a2 = ServerGuard(handle);
    for _ in 0..3 {
        unary_tag_is(&client, "B:ada").await;
    }
    assert_eq!(unaries_a2.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn pick_first_unary_pinned_procedure() {
    // Ports grpc-go@dd51b1c9 DoPickFirstUnary (interop/test_utils.go):
    // rpcCount = 100 unary RPCs, every response must carry a non-empty
    // server id and all 100 must agree (one backend despite several
    // resolved). Greeter echo tags stand in for SimpleResponse.server_id:
    // the vendored testing proto predates fill_server_id, so the
    // wire-exact TestService shape waits on a proto sync.
    const RPC_COUNT: usize = 100;
    let (addr_a, unaries_a, _guard_a) = serve_named("A").await;
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let channel = Channel::connect_uri(
        &format!(
            "ipv4:{}:{},{}:{}",
            addr_a.ip(),
            addr_a.port(),
            addr_b.ip(),
            addr_b.port()
        ),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel);

    let mut server_id = String::new();
    for i in 0..RPC_COUNT {
        let tag = client
            .say_hello(Request::new(req("ada")))
            .await
            .unwrap_or_else(|err| panic!("iteration {i}: unary failed: {err}"))
            .into_inner()
            .message()
            .to_string();
        assert!(!tag.is_empty(), "iteration {i}: empty server id");
        if i == 0 {
            server_id = tag;
        } else {
            assert_eq!(tag, server_id, "iteration {i}: backend changed");
        }
    }
    assert_eq!(server_id, "A:ada");
    assert_eq!(unaries_a.load(Ordering::SeqCst), RPC_COUNT);
    assert_eq!(unaries_b.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn pick_first_skips_dead_first_address() {
    let closed = {
        let (addr, listener) = bind().await;
        drop(listener);
        addr
    };
    let (addr_b, _, _guard_b) = serve_named("B").await;
    let channel = Channel::connect_uri(
        &format!(
            "ipv4:{}:{},{}:{}",
            closed.ip(),
            closed.port(),
            addr_b.ip(),
            addr_b.port()
        ),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel);
    // Happy Eyeballs: the refused head fails fast, the race moves to
    // the live address immediately, and the first RPC already serves.
    unary_tag_is(&client, "B:ada").await;
    unary_tag_is(&client, "B:ada").await;
}

#[test]
fn happy_eyeballs_delay_default_and_bounds() {
    let config = ChannelConfig::new();
    assert_eq!(
        config.connection_attempt_delay(),
        Duration::from_millis(250)
    );
    let min = Duration::from_millis(100);
    let max = Duration::from_secs(2);
    let fractional = Duration::from_nanos(425_123_456);
    for (requested, expected) in [
        (Duration::ZERO, min),
        (min, min),
        (fractional, Duration::from_millis(425)),
        (max, max),
        (Duration::MAX, max),
    ] {
        assert_eq!(
            config
                .happy_eyeballs_delay(requested)
                .connection_attempt_delay(),
            expected
        );
    }
}

#[tokio::test]
async fn happy_eyeballs_staggers_attempts_and_advances_only_on_current_failure() {
    // Three real peers hold the HTTP/2 handshake until we close their sockets.
    let (a, first) = bind().await;
    let (b, second) = bind().await;
    let (c, third) = bind().await;
    let (winner, _, _guard) = serve_named("winner").await;
    let delay = Duration::from_millis(400);
    let channel = Channel::connect_uri_with(
        &format!("ipv4:{a},{b},{c},{winner}"),
        ChannelConfig::new().happy_eyeballs_delay(delay),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    let start = tokio::time::Instant::now();
    let rpc = tokio::spawn(async move {
        unary_tag_is(&GreeterClient::new(channel), "winner:ada").await;
    });
    let (_second, third) = tokio::time::timeout(Duration::from_secs(10), async {
        let (first, _) = first.accept().await.expect("first dial");
        let (second, _) = second.accept().await.expect("second dial");
        assert!(start.elapsed() >= delay, "initial stagger fired early");
        drop(first); // Out-of-order failure must leave the second attempt's timer running.
        let (third, _) = third.accept().await.expect("third dial");
        assert!(start.elapsed() >= 2 * delay, "second stagger fired early");
        (second, third)
    })
    .await
    .expect("staggered dials");
    // Closing the latest attempt advances immediately even with the second
    // attempt pending. Keep the test task runnable so Tokio cannot auto-advance.
    tokio::time::pause();
    drop(third);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !rpc.is_finished() {
        assert!(
            std::time::Instant::now() < deadline,
            "dial waited for another stagger"
        );
        tokio::task::yield_now().await;
    }
    rpc.await.expect("successful unary RPC");
}

/// Keep an answer in place until the test explicitly changes phase.
/// Returning from a lookup is not an acknowledgement that the picker applied it.
struct CurrentAddrs(tokio::sync::watch::Receiver<Vec<SocketAddr>>);

impl DnsLookup for CurrentAddrs {
    fn lookup(
        &self,
        _host: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, io::Error>> + Send + '_>> {
        Box::pin(async move { Ok(self.0.borrow().clone()) })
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

#[tokio::test]
async fn removing_a_silent_peer_restarts_the_pending_dial() {
    for doc in [r#"{"loadBalancingConfig":[{"pick_first":{}}]}"#, RR_DOC] {
        let stalled = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let (ready, unaries, _server) = serve_named("ready").await;
        let (answers, current) =
            tokio::sync::watch::channel(vec![stalled.local_addr().expect("address")]);
        let config =
            ResolverConfig::with_dns_provider(fast_bounds(), Arc::new(CurrentAddrs(current)))
                .with_txt_provider(Arc::new(FixedTxt(doc)));
        let channel = Channel::connect_uri("dns:///pending.invalid:443", config)
            .await
            .expect("channel");
        let client = GreeterClient::new(channel);
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut rpc = std::pin::pin!(unary_tag(&client));
            let _silent = tokio::select! {
                peer = stalled.accept() => peer.expect("original TCP connection"),
                _ = &mut rpc => panic!("waiting for HTTP/2 SETTINGS"),
            };
            answers.send(vec![ready]).expect("refresh DNS");
            assert_eq!(rpc.await, "ready:ada");
            assert_eq!(unaries.load(Ordering::SeqCst), 1);
        })
        .await
        .expect("a silent retired peer must not stall this RPC");
    }
}

#[tokio::test]
async fn removed_address_drains_without_migrating() {
    let (release_second, second_item) = tokio::sync::watch::channel(false);
    let (addr_a, _, _guard_a) = serve_named_with_second_item("A", Some(second_item)).await;
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let (answers, current) = tokio::sync::watch::channel(vec![addr_a, addr_b]);
    let dns = Arc::new(CurrentAddrs(current));
    let config = ResolverConfig::with_dns_provider(fast_bounds(), dns);
    let channel = Channel::connect_uri("dns:///fl.invalid:443", config)
        .await
        .expect("channel");
    let client = GreeterClient::new(channel);
    unary_tag_is(&client, "A:ada").await;

    // Hold the initial answer until an A stream is actually established.
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("stream")
        .into_inner();
    assert_eq!(
        stream
            .message()
            .await
            .expect("item")
            .expect("some")
            .message(),
        "A:1:ada"
    );
    // Only now remove A. New picks must move to B while this live stream
    // continues on A; provider return alone does not prove policy adoption.
    answers.send(vec![addr_b]).expect("DNS provider is live");
    // Wait for the policy to move off A: new unaries land on B.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if unaries_b.load(Ordering::SeqCst) > 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "policy never moved off A"
        );
        match client.say_hello(Request::new(req("ada"))).await {
            Ok(response) => {
                if response.into_inner().message() == "B:ada" {
                    break;
                }
            }
            Err(status) => assert_eq!(status.code(), Code::Unavailable),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // B is now selected while A's second item is still gated. Only release
    // that item after the handoff, proving this stream was not killed/migrated.
    release_second
        .send(true)
        .expect("A stream producer is live");
    assert_eq!(
        stream
            .message()
            .await
            .expect("item")
            .expect("some")
            .message(),
        "A:2:ada"
    );
}

#[tokio::test]
async fn all_failing_fast_fails_and_wait_for_ready_recovers() {
    let closed_a = {
        let (addr, listener) = bind().await;
        drop(listener);
        addr
    };
    let closed_b = {
        let (addr, listener) = bind().await;
        drop(listener);
        addr
    };
    let channel = Channel::connect_uri(
        &format!(
            "ipv4:{}:{},{}:{}",
            closed_a.ip(),
            closed_a.port(),
            closed_b.ip(),
            closed_b.port()
        ),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel.clone());

    // Fail-fast errors at once.
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("nothing listening");
    assert_eq!(err.code(), Code::Unavailable);

    // ... and the call deadline bounds a wait-for-ready wait.
    let mut request = Request::new(req("ada"));
    request.set_wait_for_ready(true);
    request.set_timeout(Duration::from_millis(200));
    let err = GreeterClient::new(channel.clone())
        .say_hello(request)
        .await
        .expect_err("deadline bounds the wait");
    assert_eq!(err.code(), Code::DeadlineExceeded);

    // Wait-for-ready outlives the outage: bind B's port mid-wait.
    let mut request = Request::new(req("ada"));
    request.set_wait_for_ready(true);
    let mut slow = client.say_hello(request);
    tokio::select! {
        biased;
        _ = &mut slow => panic!("recovered before the server existed"),
        () = tokio::time::sleep(Duration::from_millis(300)) => {}
    }
    let listener = TcpListener::bind(closed_b).await.expect("rebind");
    let handle = tokio::spawn(async move {
        GreeterServer::new(Named {
            tag: "B",
            unaries: Arc::new(AtomicUsize::new(0)),
            second_item: None,
        })
        .serve_listener(listener)
        .await
        .ok();
    });
    let _guard = ServerGuard(handle);
    let reply = tokio::time::timeout(Duration::from_secs(10), slow)
        .await
        .expect("recovered in time")
        .expect("unary")
        .into_inner();
    assert_eq!(reply.message(), "B:ada");
}

#[tokio::test]
async fn shuffle_distributes_first_pick() {
    let config = pbrs_grpc::ServiceConfig::parse(
        r#"{"loadBalancingConfig": [{"pick_first": {"shuffleAddressList": true}}]}"#,
    )
    .expect("parses");
    let addrs = vec![
        ResolvedAddress::Tcp("10.0.0.1:80".parse().expect("addr")),
        ResolvedAddress::Tcp("10.0.0.2:80".parse().expect("addr")),
    ];
    let mut firsts = [0u32; 2];
    for _ in 0..50 {
        let policy = PickFirst::from_config(Some(&config));
        policy.update(addrs.clone()).await;
        match policy.pick().await {
            pbrs_grpc::lb::Pick::Use(ResolvedAddress::Tcp(sock)) => {
                let last = sock.ip().to_string();
                if last.starts_with("10.0.0.1") {
                    firsts[0] += 1;
                } else {
                    firsts[1] += 1;
                }
            }
            _ => panic!("expected an address pick"),
        }
    }
    assert!(
        firsts[0] >= 5 && firsts[1] >= 5,
        "shuffle split: {firsts:?}"
    );
}

#[tokio::test]
async fn weighted_shuffle_favors_heavy_endpoint() {
    let config = pbrs_grpc::ServiceConfig::parse(
        r#"{"loadBalancingConfig": [{"pick_first": {"shuffleAddressList": true}}]}"#,
    )
    .expect("parses");
    let heavy = ResolvedAddress::Tcp("10.0.1.1:80".parse().expect("addr"));
    let lights = [
        ResolvedAddress::Tcp("10.0.1.2:80".parse().expect("addr")),
        ResolvedAddress::Tcp("10.0.1.3:80".parse().expect("addr")),
        ResolvedAddress::Tcp("10.0.1.4:80".parse().expect("addr")),
    ];
    // Efraimidis–Spirakis first-pick share is weight/total: 12/15 =
    // 0.8 here. Demand > 0.6 over 200 rounds (14σ of margin).
    const ROUNDS: u32 = 200;
    let mut heavy_first = 0u32;
    for _ in 0..ROUNDS {
        let policy = PickFirst::from_config(Some(&config));
        policy
            .update_weighted(vec![
                (heavy.clone(), 12),
                (lights[0].clone(), 1),
                (lights[1].clone(), 1),
                (lights[2].clone(), 1),
            ])
            .await;
        match policy.pick().await {
            pbrs_grpc::lb::Pick::Use(addr) if addr == heavy => heavy_first += 1,
            pbrs_grpc::lb::Pick::Use(_) => {}
            _ => panic!("expected an address pick"),
        }
    }
    assert!(
        heavy_first > 120,
        "heavy-first {heavy_first}/{ROUNDS}, want > 120"
    );
}

#[tokio::test]
async fn ipv4_only_fixture_connects() {
    let (addr, _unaries, _guard) = serve_named("V4").await;
    let channel = Channel::connect_uri(
        &format!("ipv4:{}:{}", addr.ip(), addr.port()),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    unary_tag_is(&GreeterClient::new(channel), "V4:ada").await;
}

#[tokio::test]
async fn endpoint_from_shared_http_connects() {
    let (addr, _unaries, _guard) = serve_named("EP").await;
    let endpoint = Endpoint::from_shared(format!("http://{addr}")).expect("endpoint");
    let channel = endpoint.connect().await.expect("connect");
    unary_tag_is(&GreeterClient::new(channel), "EP:ada").await;
}

#[tokio::test]
async fn endpoint_connect_with_connector_uses_custom_io() {
    let (addr, _unaries, _guard) = serve_named("CONN").await;
    let endpoint = Endpoint::from_shared(format!("http://{addr}")).expect("endpoint");
    let channel = endpoint
        .connect_with_connector(move |_uri| async move {
            TcpStream::connect(addr)
                .await
                .map_err(|e| Status::unavailable(format!("connect: {e}")))
        })
        .await
        .expect("connector");
    unary_tag_is(&GreeterClient::new(channel), "CONN:ada").await;
}

#[tokio::test]
async fn endpoint_balance_list_uses_round_robin() {
    let (addr_a, unaries_a, _guard_a) = serve_named("EA").await;
    let (addr_b, unaries_b, _guard_b) = serve_named("EB").await;
    let channel = Endpoint::balance_list(
        [
            Endpoint::from_shared(format!("http://{addr_a}")).expect("a"),
            Endpoint::from_shared(format!("http://{addr_b}")).expect("b"),
        ],
        ChannelConfig::new(),
    )
    .await
    .expect("balance_list");
    let sink = Arc::new(pbrs_grpc::binlog::VecSink::new());
    let logger = pbrs_grpc::binlog::BinaryLogger::new(
        pbrs_grpc::binlog::BinaryLogFilter::parse("*").expect("filter"),
        sink.clone(),
    );
    let client = GreeterClient::new(channel.binary_logger(logger));
    let tags = [
        unary_tag(&client).await,
        unary_tag(&client).await,
        unary_tag(&client).await,
        unary_tag(&client).await,
    ];
    assert_eq!(tags, ["EA:ada", "EB:ada", "EA:ada", "EB:ada"]);
    assert_eq!(unaries_a.load(Ordering::SeqCst), 2);
    assert_eq!(unaries_b.load(Ordering::SeqCst), 2);
    let peers: Vec<_> = sink
        .records()
        .into_iter()
        .filter_map(|record| {
            record.entry.peer.map(|peer| {
                assert_eq!(
                    record.entry.event,
                    pbrs_grpc::binlog::EventType::ServerHeader
                );
                assert_eq!(peer.address, addr_a.ip().to_string());
                peer.ip_port
            })
        })
        .collect();
    assert_eq!(
        peers,
        [addr_a, addr_b, addr_a, addr_b].map(|addr| u32::from(addr.port()))
    );
}

async fn serve_named_v6(tag: &'static str) -> Option<(SocketAddr, Arc<AtomicUsize>, ServerGuard)> {
    let listener = TcpListener::bind("[::1]:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let unaries = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&unaries);
    let handle = tokio::spawn(async move {
        GreeterServer::new(Named {
            tag,
            unaries: worker,
            second_item: None,
        })
        .serve_listener(listener)
        .await
        .ok();
    });
    Some((addr, unaries, ServerGuard(handle)))
}

#[tokio::test]
async fn ipv6_only_fixture_connects() {
    // No loopback v6 on the host: nothing to prove; skip.
    let Some((addr, _unaries, _guard)) = serve_named_v6("V6").await else {
        return;
    };
    let channel = Channel::connect_uri(
        &format!("ipv6:[{}]:{}", addr.ip(), addr.port()),
        ResolverConfig::static_only(),
    )
    .await
    .expect("channel");
    unary_tag_is(&GreeterClient::new(channel), "V6:ada").await;
}

/// One fixed answer, repeated on every refresh.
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

/// A listener that accepts and holds one connection without ever
/// speaking HTTP/2. Signals when the peer's socket closes, proving
/// the losing race attempt left no established connection behind.
async fn blackhole_v6() -> Option<(SocketAddr, tokio::sync::oneshot::Receiver<()>)> {
    use tokio::io::AsyncReadExt as _;
    let listener = TcpListener::bind("[::1]:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let Ok((mut sock, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0u8; 1024];
        loop {
            match sock.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => continue,
            }
        }
        tx.send(()).ok();
    });
    Some((addr, rx))
}

#[tokio::test]
async fn broken_ipv6_races_to_ipv4_without_leak() {
    // No loopback v6 on the host: nothing to prove; skip.
    let Some((hole, eof)) = blackhole_v6().await else {
        return;
    };
    let (addr_b, _unaries_b, _guard_b) = serve_named("B").await;
    let dns = Arc::new(FixedAddrs(vec![hole, addr_b]));
    let channel = Channel::connect_uri(
        "dns:///dual.invalid:443",
        ResolverConfig::with_dns_provider(fast_bounds(), dns),
    )
    .await
    .expect("channel");
    let client = GreeterClient::new(channel);
    // The v6 head hangs in the HTTP/2 preface; the 250ms stagger
    // must start the v4 attempt instead of serializing on the 20s
    // handshake timeout.
    let start = tokio::time::Instant::now();
    unary_tag_is(&client, "B:ada").await;
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(200),
        "stagger fired before v4 won: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "raced, not serialized: {elapsed:?}"
    );
    // The hung v6 attempt's socket closed: no duplicate established
    // connection leaked.
    tokio::time::timeout(Duration::from_secs(5), eof)
        .await
        .expect("eof signal arrives")
        .expect("blackhole outlives the race");
}

#[tokio::test]
async fn tls_failover_keeps_identity() {
    let tls =
        ServerTls::new(pbrs_grpc::Identity::from_pem(SERVER_CERT, SERVER_KEY).expect("identity"))
            .expect("server tls");
    let closed = {
        let (addr, listener) = bind().await;
        drop(listener);
        addr
    };
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let channel = Channel::connect_tls_uri(
        &format!(
            "ipv4:{}:{},{}:{}",
            closed.ip(),
            closed.port(),
            addr.ip(),
            addr.port()
        ),
        ClientTls::ca("localhost", CA).expect("client tls"),
        ResolverConfig::static_only(),
    )
    .await
    .expect("tls uri");
    // The race skips the refused head transparently: the first RPC
    // already serves, and the winning dial verified the configured
    // TLS name rather than the dead IP.
    assert_eq!(say_hello(channel).await, "ada");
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

const RR_DOC: &str = r#"{"loadBalancingConfig": [{"round_robin": {}}]}"#;

/// A round_robin channel over scripted DNS answers plus a TXT service
/// config selecting `round_robin`.
async fn rr_channel_with(dns: Arc<dyn DnsLookup>, host: &str) -> Channel {
    let txt = Arc::new(FixedTxt(RR_DOC));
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

const A2_URI: &str = "dns:///a2.invalid:443";
const A2_ROUTE: &str = r#"grpc_config=[
    {"clientLanguage":["go"],"serviceConfig":{}},
    {"percentage":0,"serviceConfig":{}},
    {"clientLanguage":["RuSt"],"percentage":100,"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}},
    {"serviceConfig":{}}
]"#;
const A2_LIMIT: &str = r#"grpc_config=[{"serviceConfig":{"methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]}}]"#;
const A2_UNMATCHED: &str = r#"grpc_config=[{"clientLanguage":["go"],"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}}]"#;
const A2_INVALID: &str = r#"grpc_config=[{"unexpected":true,"serviceConfig":{}}]"#;
const A24_UNSUPPORTED: &str = r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"unknown_one":{}},{"unknown_two":{}}]}}]"#;
const A24_INVALID_FIRST: &str = r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":{"shuffleAddressList":"wrong"}},{"round_robin":{}}]}}]"#;
const A24_PICK_FIRST_STRING: &str = r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":"wrong"},{"round_robin":{}}]}}]"#;
const A24_VALID_LIMIT: &str = r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"unknown_one":{}},{"pick_first":{}}],"methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]}}]"#;
const A24_PICK_FIRST: &str =
    r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":{}}]}}]"#;
const A24_ROUND_ROBIN: &str =
    r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}}]"#;

/// Each element is one RR after its component character-strings have been joined.
struct A2Records(tokio::sync::watch::Receiver<&'static [&'static str]>);

impl TxtLookup for A2Records {
    fn fetch_txt(
        &self,
        name: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, io::Error>> + Send + '_>> {
        assert_eq!(name, "_grpc_config.a2.invalid");
        Box::pin(async move { Ok(self.0.borrow().iter().map(|s| (*s).to_owned()).collect()) })
    }
}

fn a2_resolver(
    dns: Arc<dyn DnsLookup>,
    records: &'static [&'static str],
) -> (
    ResolverConfig,
    tokio::sync::watch::Sender<&'static [&'static str]>,
) {
    let (update, rx) = tokio::sync::watch::channel(records);
    let resolver = ResolverConfig::with_dns_provider(fast_bounds(), dns)
        .with_txt_provider(Arc::new(A2Records(rx)));
    (resolver, update)
}

#[tokio::test]
async fn a2_dns_choice_routes_real_calls() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let dns = Arc::new(FixedAddrs(vec![a, b]));
    let (resolver, _) = a2_resolver(dns.clone(), &["note=before", A2_ROUTE, "note=after"]);
    let routed = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect("matching A2 choice");
    assert_eq!(routed.authority(), "a2.invalid:443");
    // A handle-local document leaves the shared DNS picker in charge.
    let local = routed
        .clone()
        .service_config(r#"{"loadBalancingConfig":[{"pick_first":{}}]}"#)
        .unwrap();
    let client = GreeterClient::new(routed);
    let local = GreeterClient::new(local);
    unary_tag_is(&client, "A:ada").await;
    unary_tag_is(&local, "B:ada").await;
    unary_tag_is(&local, "A:ada").await;
    unary_tag_is(&client, "B:ada").await;

    let (resolver, _) = a2_resolver(dns.clone(), &[A2_UNMATCHED]);
    let unmatched = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect("no matching choice");
    let client = GreeterClient::new(unmatched.clone());
    let picked = unary_tag(&client).await;
    unary_tag_is(&client, &picked).await;
    // A programmatic service config remains ordinary JSON. The cap applies to a real call.
    let bare = unmatched
        .service_config(r#"{"methodConfig":[{"name":[{}],"maxRequestMessageBytes":1}]}"#)
        .expect("bare service config");
    let err = GreeterClient::new(bare)
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("size cap");
    assert_eq!(err.code(), Code::ResourceExhausted);

    let (resolver, _) = a2_resolver(dns, &[A2_INVALID]);
    let err = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect_err("invalid first config");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn a2_dns_legacy_policy_and_modern_precedence_route_real_calls() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let dns = Arc::new(FixedAddrs(vec![a, b]));
    for (records, alternate) in [
        (
            &[r#"grpc_config=[{"serviceConfig":{"loadBalancingPolicy":"round_robin"}}]"#][..],
            true,
        ),
        (
            &[r#"grpc_config=[{"serviceConfig":{"loadBalancingPolicy":"ROUND_ROBIN"}}]"#][..],
            true,
        ),
        (
            &[
                r#"grpc_config=[{"serviceConfig":{"loadBalancingPolicy":"round_robin","loadBalancingConfig":[{"pick_first":{}}]}}]"#,
            ][..],
            false,
        ),
        (
            &[
                r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"unknown_one":{}},{"round_robin":{}},{"pick_first":{}}]}}]"#,
            ][..],
            true,
        ),
        (
            &[
                r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"unknown_one":{}},{"round_robin":{}},{"pick_first":{"shuffleAddressList":"wrong"}}]}}]"#,
            ][..],
            true,
        ),
        (
            &[
                r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}},{"pick_first":"wrong"}]}}]"#,
            ][..],
            true,
        ),
    ] {
        let (resolver, _) = a2_resolver(dns.clone(), records);
        let channel = Channel::connect_uri(A2_URI, resolver)
            .await
            .expect("policy");
        let client = GreeterClient::new(channel);
        let first = unary_tag(&client).await;
        let second = unary_tag(&client).await;
        assert_eq!(first != second, alternate, "{records:?}");
        unary_tag_is(&client, &first).await;
        unary_tag_is(&client, &second).await;
    }

    for records in [&[A24_INVALID_FIRST], &[A24_PICK_FIRST_STRING]] {
        let (resolver, _) = a2_resolver(dns.clone(), records);
        let err = Channel::connect_uri(A2_URI, resolver)
            .await
            .expect_err("invalid first supported policy");
        assert_eq!(err.code(), Code::InvalidArgument);
    }
}

#[tokio::test]
async fn a2_dns_invalid_refresh_preserves_the_effective_policy() {
    assert_invalid_dns_refresh_keeps_limit(&[A2_INVALID], &[A24_VALID_LIMIT]).await;
}

const A17_INVALID: &str = r#"grpc_config=[{"serviceConfig":{"healthCheckConfig":false}}]"#;

#[tokio::test]
async fn a17_dns_rejects_invalid_initial_health_config() {
    let (addr, _, _guard) = serve_named("A").await;
    let (resolver, _) = a2_resolver(Arc::new(FixedAddrs(vec![addr])), &[A17_INVALID]);
    let err = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect_err("invalid health config");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn a17_dns_invalid_health_refresh_preserves_the_effective_policy() {
    let null_health = &[r#"grpc_config=[{"serviceConfig":{
        "healthCheckConfig":null,
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    assert_invalid_dns_refresh_keeps_limit(&[A17_INVALID], null_health).await;
}

#[tokio::test]
async fn a21_dns_unsupported_lb_refresh_preserves_the_effective_policy() {
    let (resolver, _) = a2_resolver(
        Arc::new(FixedAddrs(vec![socket("127.0.0.1", 80)])),
        &[A24_UNSUPPORTED],
    );
    let err = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect_err("no supported initial policy");
    assert_eq!(err.code(), Code::InvalidArgument);
    assert_invalid_dns_refresh_keeps_limit(&[A24_UNSUPPORTED], &[A24_VALID_LIMIT]).await;
}

#[tokio::test]
async fn a24_dns_refresh_validates_only_the_first_supported_policy() {
    // The accepted refresh keeps pick_first and its single backend. The new
    // request limit is observable even though a later policy's option is invalid.
    let valid = &[r#"grpc_config=[{"serviceConfig":{
        "loadBalancingConfig":[{"unknown_one":{}},{"pick_first":{}},{"pick_first":{"shuffleAddressList":"wrong"}}],
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    assert_invalid_dns_refresh_keeps_limit(&[A24_INVALID_FIRST], valid).await;
}

#[tokio::test]
async fn a24_dns_rejects_string_pick_first_on_refresh() {
    let null_policy = &[r#"grpc_config=[{"serviceConfig":{
        "loadBalancingConfig":[{"pick_first":null}],
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    assert_invalid_dns_refresh_keeps_limit(&[A24_PICK_FIRST_STRING], null_policy).await;
}

async fn wait_for_dns_policy(channel: &Channel, name: &str, cap: Option<usize>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !channel.service_config_doc().is_some_and(|doc| {
            doc.lb_policies().first().is_some_and(|p| p.name() == name)
                && doc
                    .method_config("helloworld.Greeter", "SayHello")
                    .and_then(|m| m.max_request_message_bytes)
                    == cap
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("channel adopted DNS service config");
}

const DNS_MALFORMED: &[&str] = &["grpc_config=[{"];
const DNS_EXCLUDED: &[&str] = &[
    r#"grpc_config=[{"percentage":0,"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}}]"#,
];
const DNS_DEFAULT: &str = r#"{
    "loadBalancingConfig":[{"pick_first":{}}],
    "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
}"#;

#[tokio::test]
async fn dns_startup_invalid_without_default_recovers_pending_rpc() {
    let (a, calls_a, _guard_a) = serve_named("A").await;
    let (b, calls_b, _guard_b) = serve_named("B").await;
    for initial in [DNS_MALFORMED, &[A24_PICK_FIRST_STRING]] {
        let (resolver, records) = a2_resolver(Arc::new(FixedAddrs(vec![a, b])), initial);
        let resolver = resolver.with_dns_service_config_recovery(None);
        let channel = Channel::connect_uri(A2_URI, resolver)
            .await
            .expect("recoverable startup")
            .max_concurrent_rpcs(1);
        let client = GreeterClient::new(channel.clone());
        let fail_fast = || client.say_hello(Request::new(req("ada")));
        let wait_ready = || {
            let mut request = Request::new(req("ada"));
            request.set_wait_for_ready(true);
            request
        };
        let err = tokio::time::timeout(Duration::from_secs(5), fail_fast())
            .await
            .expect("fail-fast completes before DNS recovery")
            .unwrap_err();
        assert_eq!(err.code(), Code::Unavailable);
        let mut timed = wait_ready();
        timed.set_timeout(Duration::from_millis(50));
        let err = tokio::time::timeout(Duration::from_secs(5), client.say_hello(timed))
            .await
            .expect("deadline bounds the wait")
            .unwrap_err();
        assert_eq!(err.code(), Code::DeadlineExceeded);

        // Poll twice with a one-RPC budget. Cancelling the first waiter must
        // return its permit before the second waiter can reach the picker.
        for cancel in [true, false] {
            let mut waiting = client.say_hello(wait_ready());
            tokio::select! {
                biased;
                result = &mut waiting => panic!("call completed before recovery: {result:?}"),
                () = tokio::task::yield_now() => {}
            }
            assert_eq!(
                fail_fast().await.unwrap_err().code(),
                Code::ResourceExhausted
            );
            assert!(!channel.connected());
            if cancel {
                if initial == DNS_MALFORMED {
                    waiting.handle().cancel();
                    let error = tokio::time::timeout(Duration::from_secs(5), waiting)
                        .await
                        .expect("cancelled before recovery")
                        .unwrap_err();
                    assert_eq!(error.code(), Code::Cancelled);
                } else {
                    drop(waiting);
                }
                continue;
            }
            // Only TXT changes. The address set is identical throughout.
            records.send(&[A24_ROUND_ROBIN]).unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(5), waiting)
                .await
                .expect("pending call woke after DNS recovery")
                .unwrap();
            assert_eq!(reply.into_inner().message(), "A:ada");
        }
        unary_tag_is(&client, "B:ada").await;
        drop(client);
        drop(channel);
        tokio::time::timeout(Duration::from_secs(5), records.closed())
            .await
            .expect("last channel owner stopped TXT refresh");
    }
    assert_eq!(calls_a.load(Ordering::SeqCst), 2);
    assert_eq!(calls_b.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn dns_startup_pending_unary_keeps_its_original_request_limit() {
    use pbrs::Serialize;

    // Keep the same endpoint and picker. Only the selected method limit changes.
    let reserved = common::reserve_loopback();
    let dns = Arc::new(FixedAddrs(vec![reserved.addr()]));
    let (resolver, records) = a2_resolver(dns, &[A24_PICK_FIRST]);
    let channel = Channel::connect_uri(A2_URI, resolver.with_dns_service_config_recovery(None))
        .await
        .unwrap()
        .max_concurrent_rpcs(1);
    let client = GreeterClient::new(channel.clone());
    let large = || {
        let mut request = Request::new(req("too long for sixteen bytes"));
        request.set_wait_for_ready(true);
        request.set_timeout(Duration::from_secs(10));
        request
    };
    assert_eq!(large().get_ref().serialize().unwrap().len(), 28);
    let mut waiting = client.say_hello(large());
    tokio::select! {
        biased;
        result = &mut waiting => panic!("call completed before listen: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);

    let capped = &[r#"grpc_config=[{"serviceConfig":{
        "loadBalancingConfig":[{"pick_first":{}}],
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    records.send(capped).unwrap();
    tokio::select! {
        result = &mut waiting => panic!("call completed before listen: {result:?}"),
        () = wait_for_dns_policy(&channel, "pick_first", Some(16)) => {}
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let service = Named {
        tag: "A",
        unaries: calls.clone(),
        second_item: None,
    };
    let _guard = common::serve_on(reserved.listen(), service, pbrs_grpc::ServerConfig::new());
    let reply = waiting.await.expect("previously admitted request");
    assert_eq!(reply.into_inner().message(), "A:too long for sixteen bytes");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let err = client.say_hello(large()).await.unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    unary_tag_is(&client, "A:ada").await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // With the method limit removed, isolate the local channel limit.
    records.send(&[A24_PICK_FIRST]).unwrap();
    wait_for_dns_policy(&channel, "pick_first", None).await;
    let limited = GreeterClient::new(channel.max_encoding_message_size(16));
    let err = limited.say_hello(large()).await.unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    client
        .say_hello(large())
        .await
        .expect("both limits removed");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn dns_startup_empty_answer_clears_channelz_failure_without_address_churn() {
    use pbrs_grpc::channelz::{Channelz, ChannelzService, GetTopChannelsRequest, State};

    async fn state(uri: &str) -> Option<State> {
        let mut query = GetTopChannelsRequest::new();
        query.set_max_results(1000);
        let channels = ChannelzService::shared_global()
            .get_top_channels(Request::new(query))
            .await
            .unwrap();
        channels
            .get_ref()
            .channel()
            .into_iter()
            .find(|ch| ch.data().target().to_str() == Ok(uri))
            .map(|ch| ch.data().state().state())
    }

    let (a, calls, _guard) = serve_named("A").await;
    let uri = format!("dns:///a2.invalid:{}", a.port());
    let (resolver, records) = a2_resolver(Arc::new(FixedAddrs(vec![a])), DNS_MALFORMED);
    let channel = Channel::connect_uri(&uri, resolver.with_dns_service_config_recovery(None))
        .await
        .unwrap();
    assert_eq!(state(&uri).await, Some(State::TransientFailure));
    records.send(&[]).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while state(&uri).await != Some(State::Idle) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an absent config permits lazy connection");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let client = GreeterClient::new(channel);
    unary_tag_is(&client, "A:ada").await;
    assert_eq!(state(&uri).await, Some(State::Ready));
    drop(client);
    assert_eq!(state(&uri).await, None);
}

#[tokio::test]
async fn default_service_config_selects_a_static_picker_and_respects_setter_order() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let uri = format!("ipv4:{a},{b}");
    let rr = r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#;
    let resolver = ResolverConfig::static_only()
        .with_dns_service_config_recovery(None)
        .with_default_service_config(rr);
    let channel = Channel::connect_uri(&uri, resolver).await.unwrap();
    let client = GreeterClient::new(channel);
    for tag in ["A:ada", "B:ada", "A:ada", "B:ada"] {
        unary_tag_is(&client, tag).await;
    }

    let invalid = ResolverConfig::static_only().with_default_service_config("invalid");
    let err = Channel::connect_uri(&uri, invalid.clone())
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    let dns_only = invalid.with_dns_service_config_recovery(Some(rr));
    let channel = Channel::connect_uri(&uri, dns_only).await.unwrap();
    assert!(channel.service_config_doc().is_none());

    let (resolver, _) = a2_resolver(Arc::new(FixedAddrs(vec![a, b])), &[A24_PICK_FIRST]);
    let resolver = resolver.with_default_service_config(rr);
    let client = GreeterClient::new(Channel::connect_uri(A2_URI, resolver).await.unwrap());
    let first = unary_tag(&client).await;
    unary_tag_is(&client, &first).await;
}

#[tokio::test]
async fn dns_startup_applies_default_until_dns_selects_a_config() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    for (initial, default) in [
        (DNS_MALFORMED, Some(DNS_DEFAULT)),
        (&[A24_PICK_FIRST_STRING], Some(DNS_DEFAULT)),
        (DNS_EXCLUDED, Some(DNS_DEFAULT)),
        (&[], Some(DNS_DEFAULT)),
        (DNS_EXCLUDED, None),
        (&[], None),
    ] {
        let (resolver, records) = a2_resolver(Arc::new(FixedAddrs(vec![a, b])), initial);
        let resolver = resolver.with_dns_service_config_recovery(default);
        let channel = Channel::connect_uri(A2_URI, resolver).await.unwrap();
        let client = GreeterClient::new(channel.clone());
        unary_tag_is(&client, "A:ada").await;
        let large = || client.say_hello(Request::new(req("too long for sixteen bytes")));
        if default.is_some() {
            assert_eq!(large().await.unwrap_err().code(), Code::ResourceExhausted);
        } else {
            assert_eq!(
                large().await.unwrap().into_inner().message(),
                "A:too long for sixteen bytes"
            );
        }
        records.send(&[A24_ROUND_ROBIN]).unwrap();
        wait_for_dns_policy(&channel, "round_robin", None).await;
        assert_eq!(
            large().await.unwrap().into_inner().message(),
            "A:too long for sixteen bytes"
        );
        unary_tag_is(&client, "B:ada").await;
    }
}

#[tokio::test]
async fn dns_startup_validates_default_and_distinguishes_selected_empty_config() {
    let (a, _, _guard) = serve_named("A").await;
    let dns = Arc::new(FixedAddrs(vec![a]));
    let (resolver, _) = a2_resolver(dns.clone(), &[A24_ROUND_ROBIN]);
    let invalid = r#"{"loadBalancingConfig":[{"pick_first":"wrong"}]}"#;
    let resolver = resolver.with_dns_service_config_recovery(Some(invalid));
    let err = Channel::connect_uri(A2_URI, resolver).await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);

    let (resolver, records) = a2_resolver(dns, &[r#"grpc_config=[{"serviceConfig":{}}]"#]);
    let resolver = resolver.with_dns_service_config_recovery(Some(DNS_DEFAULT));
    let channel = Channel::connect_uri(A2_URI, resolver).await.unwrap();
    let client = GreeterClient::new(channel.clone());
    let large = || client.say_hello(Request::new(req("too long for sixteen bytes")));
    large()
        .await
        .expect("explicit empty config overrides default");
    records.send(&[]).unwrap();
    wait_for_dns_policy(&channel, "pick_first", Some(16)).await;
    assert_eq!(large().await.unwrap_err().code(), Code::ResourceExhausted);
}

/// Count server-side TCP connections, including streams on retired pickers.
async fn serve_counted(
    tag: &'static str,
    gate: tokio::sync::watch::Receiver<bool>,
) -> (SocketAddr, tokio::sync::watch::Receiver<usize>, ServerGuard) {
    let (addr, listener) = bind().await;
    let server = GreeterServer::new(Named {
        tag,
        unaries: Arc::new(AtomicUsize::new(0)),
        second_item: Some(gate),
    });
    let (count, rx) = tokio::sync::watch::channel(0);
    let handle = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (io, _) = accepted.expect("accept");
                    connections.spawn(server.clone().serve_connection(io));
                }
                _ = connections.join_next(), if !connections.is_empty() => {}
            }
            count.send_replace(connections.len());
        }
    });
    (addr, rx, ServerGuard(handle))
}

async fn wait_for_sockets(count: &mut tokio::sync::watch::Receiver<usize>, want: usize) {
    tokio::time::timeout(Duration::from_secs(5), count.wait_for(|n| *n == want))
        .await
        .expect("live socket count settled")
        .expect("server running");
}

#[tokio::test]
async fn dns_refresh_changes_runtime_balancer() {
    let (release, gate) = tokio::sync::watch::channel(false);
    let (a, mut sockets_a, _guard_a) = serve_counted("A", gate.clone()).await;
    let (b, mut sockets_b, _guard_b) = serve_counted("B", gate).await;
    let (resolver, records) = a2_resolver(Arc::new(FixedAddrs(vec![a, b])), &[A24_PICK_FIRST]);
    let channel = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect("pick_first")
        .max_concurrent_rpcs(2);
    let client = GreeterClient::new(channel.clone());
    for _ in 0..32 {
        unary_tag_is(&client, "A:ada").await;
    }
    assert!(channel.connected());
    let mut held = client
        .server_hello(Request::new(req("ada")))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(held.message().await.unwrap().unwrap().message(), "A:1:ada");

    // Match the peer's 32-call phase, then switch twice more as soon as each
    // adopted config is observable. The first A stream stays open throughout.
    for pairs in [16, 1, 1] {
        records.send(&[A24_ROUND_ROBIN]).unwrap();
        wait_for_dns_policy(&channel, "round_robin", None).await;
        assert!(
            !channel.connected(),
            "old stream belongs to the retired picker"
        );
        for _ in 0..pairs {
            unary_tag_is(&client, "A:ada").await;
            unary_tag_is(&client, "B:ada").await;
        }

        assert!(channel.connected());

        // The parked A stream and one live connection per RR backend.
        wait_for_sockets(&mut sockets_a, 2).await;
        wait_for_sockets(&mut sockets_b, 1).await;

        // Occupy both RPC slots across the transition back to pick_first.
        unary_tag_is(&client, "A:ada").await;
        let mut cancelled = client
            .server_hello(Request::new(req("ada")))
            .await
            .expect("second stream")
            .into_inner();
        assert_eq!(
            cancelled.message().await.unwrap().unwrap().message(),
            "B:1:ada"
        );
        records.send(&[A24_PICK_FIRST]).unwrap();
        wait_for_dns_policy(&channel, "pick_first", None).await;
        assert!(!channel.connected());
        let err = client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("both permits held");
        assert_eq!(err.code(), Code::ResourceExhausted);
        drop(cancelled);
        for _ in 0..4 {
            unary_tag_is(&client, "A:ada").await;
        }
        // The old RR pair drains after cancellation. Only the original
        // stream and the current sticky connection should remain.
        wait_for_sockets(&mut sockets_a, 2).await;
        wait_for_sockets(&mut sockets_b, 0).await;
    }
    release.send(true).expect("A stream still live");
    tokio::time::timeout(Duration::from_secs(5), async {
        assert_eq!(held.message().await.unwrap().unwrap().message(), "A:2:ada");
        assert!(held.message().await.unwrap().is_none());
    })
    .await
    .expect("original stream drained");
    drop(held);
    wait_for_sockets(&mut sockets_a, 1).await;
    drop(client);
    drop(channel);
    wait_for_sockets(&mut sockets_a, 0).await;
}

#[tokio::test]
async fn dns_refresh_retries_a_pending_pick_with_the_new_hash_config() {
    let (a, calls, _guard) = serve_named("A").await;
    let (resolver, records) = a2_resolver(
        Arc::new(FixedAddrs(vec![a])),
        &[
            r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"ring_hash":{"minRingSize":100}}]}}]"#,
        ],
    );
    let channel = Channel::connect_uri(A2_URI, resolver)
        .await
        .unwrap()
        .max_concurrent_rpcs(1);
    let client = GreeterClient::new(channel);
    let mut request = Request::new(req("ada"));
    request.metadata_mut().set("x-session", "one").unwrap();
    request.set_wait_for_ready(true);
    let waiting = client.say_hello(request);
    tokio::pin!(waiting);
    // No hash source yet. Poll the RPC into the picker and observe the
    // admission permit before changing the config of the same policy.
    tokio::select! {
        biased;
        result = &mut waiting => panic!("unexpected completion: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    records
        .send(&[
            r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"ring_hash":{
        "minRingSize":100,"requestHashHeader":"x-session"
    }}]}}]"#,
        ])
        .unwrap();
    let response = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("pending pick switched to the new hash source")
        .unwrap();
    assert_eq!(response.into_inner().message(), "A:ada");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    unary_tag_is(&client, "A:ada").await;
}

#[tokio::test]
async fn dns_refresh_preserves_round_robin_cursor_and_last_good_picker() {
    assert_last_good_picker(false).await;
}

#[tokio::test]
async fn dns_startup_invalid_refresh_keeps_dns_policy_over_caller_default() {
    assert_last_good_picker(true).await;
}

async fn assert_last_good_picker(with_default: bool) {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let (addresses, rx) = tokio::sync::watch::channel(vec![a]);
    let (resolver, records) = a2_resolver(Arc::new(CurrentAddrs(rx)), &[A24_ROUND_ROBIN]);
    let resolver = if with_default {
        resolver.with_dns_service_config_recovery(Some(DNS_DEFAULT))
    } else {
        resolver
    };
    let channel = Channel::connect_uri(A2_URI, resolver).await.unwrap();
    let client = GreeterClient::new(channel.clone());
    unary_tag_is(&client, "A:ada").await;

    // Seeing B proves the invalid policy refresh reached the live picker.
    records.send(&[A24_PICK_FIRST_STRING]).unwrap();
    addresses.send(vec![a, b]).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while unary_tag(&client).await != "B:ada" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("new address reached");
    wait_for_dns_policy(&channel, "round_robin", None).await;
    unary_tag_is(&client, "A:ada").await;

    // The new method cap must apply without restarting rotation at A.
    let with_cap = &[r#"grpc_config=[{"serviceConfig":{
        "loadBalancingConfig":[{"round_robin":{}}],
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    records.send(with_cap).unwrap();
    wait_for_dns_policy(&channel, "round_robin", Some(16)).await;
    unary_tag_is(&client, "B:ada").await;
    let err = client
        .say_hello(Request::new(req("too long for sixteen bytes")))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);
}

async fn assert_invalid_dns_refresh_keeps_limit(
    invalid: &'static [&'static str],
    valid: &'static [&'static str],
) {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let (addresses, rx) = tokio::sync::watch::channel(vec![a]);
    let (resolver, records) = a2_resolver(Arc::new(CurrentAddrs(rx)), &[A2_LIMIT]);
    let channel = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect("valid initial choice");
    let client = GreeterClient::new(channel);
    let long_name = "too long for sixteen bytes";
    unary_tag_is(&client, "A:ada").await;
    let err = client
        .say_hello(Request::new(req(long_name)))
        .await
        .expect_err("initial cap");
    assert_eq!(err.code(), Code::ResourceExhausted);

    // A successful call on B proves the resolver consumed the new address generation.
    records.send(invalid).expect("TXT provider is live");
    addresses.send(vec![b]).expect("DNS provider is live");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match client.say_hello(Request::new(req("ada"))).await {
                Ok(reply) if reply.get_ref().message() == "B:ada" => return,
                Ok(_) => {}
                Err(err) => assert_eq!(err.code(), Code::Unavailable),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("new address serves despite invalid config");
    let err = client
        .say_hello(Request::new(req(long_name)))
        .await
        .expect_err("last good cap");
    assert_eq!(err.code(), Code::ResourceExhausted);

    // No matching outer A2 choice falls back to the channel's empty default.
    records
        .send(&[A2_UNMATCHED])
        .expect("unmatched replacement");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match client.say_hello(Request::new(req(long_name))).await {
                Ok(reply) => {
                    assert_eq!(reply.into_inner().message(), "B:too long for sixteen bytes");
                    return;
                }
                Err(err) => assert_eq!(err.code(), Code::ResourceExhausted),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no matching choice lifts the cap on the current backend");

    // A later explicit list can restore the cap when one of its entries is supported.
    records.send(valid).expect("valid matching replacement");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Err(err) = client.say_hello(Request::new(req(long_name))).await {
                assert_eq!(err.code(), Code::ResourceExhausted);
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("later valid choice restores the cap");
    unary_tag_is(&client, "B:ada").await;
}

#[tokio::test(start_paused = true)]
async fn a2_dns_generation_tracks_the_selected_config() {
    let dns = Arc::new(Script::new(vec![Step::Addrs(vec![socket(
        "127.0.0.1",
        80,
    )])]));
    let (resolver, records) = a2_resolver(dns.clone(), &[A2_ROUTE]);
    let target = parse_target_uri(A2_URI).expect("target");
    let built = resolver_for(&target, &resolver).await.expect("resolver");
    let mut snapshots = built.watch.clone();
    assert_eq!(built.initial.generation(), 0);
    records
        .send(&["note=changed", A2_ROUTE])
        .expect("source update");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(dns.calls() > 1);
    assert_eq!(snapshots.borrow().generation(), 0);
    records.send(&[A2_LIMIT]).expect("new selected config");
    wait_generation(&mut snapshots, 1).await;
    let snapshot = snapshots.borrow();
    assert_eq!(snapshot.addresses(), built.initial.addresses());
    let json = snapshot.service_config().expect("selected service config");
    let doc = pbrs_grpc::ServiceConfig::parse(json).expect("parse selected object");
    assert_eq!(
        doc.method_config("helloworld.Greeter", "SayHello")
            .expect("method default")
            .max_request_message_bytes,
        Some(16)
    );
}

#[tokio::test(start_paused = true)]
async fn failed_redials_keep_backoff_until_success_or_retirement() {
    use pbrs_grpc::lb::{LbPolicy, LeastRequest, Pick, RingHash, RoundRobin, WeightedRoundRobin};

    let addr = ResolvedAddress::Tcp(socket("127.0.0.1", 443));
    let down = Status::unavailable("dial failed");
    // 1.25s lies between the largest first delay and the smallest second
    // delay (1.6s with 20% jitter). No wall clock or random seed is needed.
    let elapsed = Duration::from_millis(1250);
    for policy in [
        LbPolicy::RoundRobin(RoundRobin::new()),
        LbPolicy::WeightedRoundRobin(WeightedRoundRobin::from_config(None)),
        LbPolicy::RingHash(RingHash::from_config(None)),
        LbPolicy::LeastRequest(LeastRequest::from_config(None)),
    ] {
        policy.update(vec![addr.clone()]).await;
        for reset_by_success in [true, false] {
            assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Use(_)));
            policy.note_failure(&addr, down.clone()).await;
            assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Fail(_)));
            tokio::time::advance(elapsed).await;
            assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Use(_)));
            policy.note_failure(&addr, down.clone()).await;
            tokio::time::advance(elapsed).await;
            assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Fail(_)));
            tokio::time::advance(elapsed).await;
            assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Use(_)));
            if reset_by_success {
                policy.note_success(&addr).await;
            } else {
                policy.update(Vec::new()).await;
                policy.note_failure(&addr, down.clone()).await;
                policy.update(vec![addr.clone()]).await;
            }
        }
        policy.note_failure(&addr, down.clone()).await;
        tokio::time::advance(elapsed).await;
        assert!(matches!(policy.pick_hash(Some(0)).await, Pick::Use(_)));
    }
}

#[tokio::test]
async fn round_robin_distributes_evenly() {
    let (addr_a, unaries_a, _guard_a) = serve_named("A").await;
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let (addr_c, unaries_c, _guard_c) = serve_named("C").await;
    let dns = Arc::new(FixedAddrs(vec![addr_a, addr_b, addr_c]));
    let channel = rr_channel_with(dns, "rr.invalid").await;
    let client = GreeterClient::new(channel);

    // Strict rotation: exact order, then exact thirds over 60 RPCs.
    let mut tags = Vec::new();
    for _ in 0..6 {
        tags.push(unary_tag(&client).await);
    }
    assert_eq!(
        tags,
        vec!["A:ada", "B:ada", "C:ada", "A:ada", "B:ada", "C:ada"]
    );
    for _ in 0..54 {
        unary_tag(&client).await;
    }
    assert_eq!(unaries_a.load(Ordering::SeqCst), 20);
    assert_eq!(unaries_b.load(Ordering::SeqCst), 20);
    assert_eq!(unaries_c.load(Ordering::SeqCst), 20);
}

#[tokio::test]
async fn round_robin_skips_dead_backend() {
    let (closed, listener) = bind().await;
    drop(listener);
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let (addr_c, unaries_c, _guard_c) = serve_named("C").await;
    let dns = Arc::new(FixedAddrs(vec![closed, addr_b, addr_c]));
    let channel = rr_channel_with(dns, "rr.invalid").await;
    let client = GreeterClient::new(channel);

    // Fail-fast: the first rotation hits the dead port and errors
    // once; afterwards the survivors split evenly.
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("first rotation hits the dead port");
    assert_eq!(err.code(), Code::Unavailable);
    for _ in 0..40 {
        let tag = unary_tag(&client).await;
        assert!(tag == "B:ada" || tag == "C:ada", "no stale route: {tag}");
    }
    assert_eq!(unaries_b.load(Ordering::SeqCst), 20);
    assert_eq!(unaries_c.load(Ordering::SeqCst), 20);
}

#[tokio::test]
async fn round_robin_churn_removes_and_recovers() {
    let (addr_a, unaries_a, _guard_a) = serve_named("A").await;
    let (addr_b, unaries_b, _guard_b) = serve_named("B").await;
    let (answers, current) = tokio::sync::watch::channel(vec![addr_a, addr_b]);
    let dns = Arc::new(CurrentAddrs(current));
    let channel = rr_channel_with(dns, "rr.invalid").await;
    let client = GreeterClient::new(channel);

    // Phase 1: both serve in rotation.
    let mut tags = Vec::new();
    for _ in 0..4 {
        tags.push(unary_tag(&client).await);
    }
    assert_eq!(tags, vec!["A:ada", "B:ada", "A:ada", "B:ada"]);

    // Phase 2: hold B-only until the picker demonstrates removal. A DNS
    // refresh can happen between any two RPCs; recovery must not race these
    // assertions. Six B replies witness adoption, then ten more must leave
    // A's counter frozen. Keep the original finite wait and exact results.
    answers.send(vec![addr_b]).expect("DNS provider is live");
    let mut consecutive_b = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while consecutive_b < 6 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "A removed from rotation"
        );
        if unary_tag(&client).await == "B:ada" {
            consecutive_b += 1;
        } else {
            consecutive_b = 0;
        }
    }
    let frozen_a = unaries_a.load(Ordering::SeqCst);
    for _ in 0..10 {
        assert_eq!(unary_tag(&client).await, "B:ada");
    }
    assert_eq!(unaries_a.load(Ordering::SeqCst), frozen_a);

    // Phase 3 starts only after removal was observed and checked. A returns
    // and serves again (fresh dial, no stale conn).
    answers
        .send(vec![addr_a, addr_b])
        .expect("DNS provider is live");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut recovered = false;
    while tokio::time::Instant::now() < deadline {
        if unary_tag(&client).await == "A:ada" {
            recovered = true;
            break;
        }
    }
    assert!(recovered, "A rejoins rotation");
    assert!(unaries_b.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn round_robin_all_down_fails_fast() {
    let (closed_a, listener_a) = bind().await;
    drop(listener_a);
    let (closed_b, listener_b) = bind().await;
    drop(listener_b);
    let dns = Arc::new(FixedAddrs(vec![closed_a, closed_b]));
    let channel = rr_channel_with(dns, "rr.invalid").await;
    let client = GreeterClient::new(channel);

    for _ in 0..2 {
        let err = client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("all backends down");
        assert_eq!(err.code(), Code::Unavailable);
    }
}
