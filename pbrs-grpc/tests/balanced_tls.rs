//! Balanced channels whose endpoints use TLS or Unix sockets.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "tests"
)]

mod common;

use common::{Echo, req};
use pbrs_grpc::{
    BearerCredentials, Channel, ChannelConfig, ClientTls, Code, Endpoint, GreeterClient,
    GreeterServer, Identity, Request, Router, Rpc, ServerTls, Status,
};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

const CA: &str = include_str!("tls_data/ca.crt");
const OTHER_CA: &str = include_str!("tls_data/other.crt");

/// Scheme and authorization of each call, and the connections they used.
#[derive(Clone, Default)]
struct Seen {
    calls: Arc<Mutex<Vec<String>>>,
    peers: Arc<Mutex<BTreeSet<SocketAddr>>>,
}

impl Seen {
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn connections(&self) -> usize {
        self.peers.lock().unwrap().len()
    }

    fn router(&self) -> Router {
        let seen = self.clone();
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(move |rpc: &mut Rpc| {
                let token = rpc.metadata().get("authorization").unwrap_or("none");
                let scheme = rpc.scheme().unwrap_or("none");
                seen.calls.lock().unwrap().push(format!("{scheme} {token}"));
                seen.peers.lock().unwrap().extend(rpc.remote_addr());
                Ok(())
            })
    }
}

fn server_tls() -> ServerTls {
    let cert = include_str!("tls_data/server.crt");
    let key = include_str!("tls_data/server.key");
    ServerTls::new(Identity::from_pem(cert, key).expect("identity")).expect("tls")
}

async fn serve(tls: bool) -> (String, Seen) {
    let seen = Seen::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let router = seen.router();
    tokio::spawn(async move {
        if tls {
            router
                .serve_tls_with_shutdown(listener, std::future::pending(), server_tls())
                .await
        } else {
            router.serve_listener(listener).await
        }
    });
    let scheme = if tls { "https" } else { "http" };
    (format!("{scheme}://{address}"), seen)
}

fn trust(ca: &str) -> ClientTls {
    ClientTls::ca("localhost", ca).expect("tls")
}

fn endpoint(uri: &str) -> Endpoint {
    Endpoint::from_shared(uri).expect("endpoint")
}

fn secure(uri: &str, tls: &ClientTls) -> Endpoint {
    endpoint(uri).tls_config(tls.clone()).expect("https")
}

async fn call(channel: &Channel) -> Result<(), Status> {
    let call = GreeterClient::new(channel.clone());
    let answer = call.say_hello(Request::new(req("x")));
    tokio::time::timeout(Duration::from_secs(10), answer)
        .await
        .expect("no hang")
        .map(drop)
}

#[tokio::test]
async fn tls_endpoints_share_the_calls_and_carry_credentials() {
    let (first, first_seen) = serve(true).await;
    let (second, second_seen) = serve(true).await;
    let tls = trust(CA);
    let channel = Endpoint::balance_list(
        [secure(&first, &tls), secure(&second, &tls)],
        ChannelConfig::new(),
    )
    .await
    .expect("channel");
    assert_eq!(channel.scheme(), "https");
    let channel = channel.call_credentials(BearerCredentials::fixed("secret"));
    for _ in 0..4 {
        call(&channel).await.expect("served");
    }
    assert_eq!(first_seen.calls(), ["https Bearer secret"; 2]);
    assert_eq!(second_seen.calls(), ["https Bearer secret"; 2]);
}

#[tokio::test]
async fn each_endpoint_verifies_its_server_with_its_own_settings() {
    let (good, good_seen) = serve(true).await;
    let (bad, bad_seen) = serve(true).await;
    let channel = Endpoint::balance_list(
        [secure(&bad, &trust(OTHER_CA)), secure(&good, &trust(CA))],
        ChannelConfig::new(),
    )
    .await
    .expect("channel");
    let mut failed = 0;
    for _ in 0..4 {
        failed += usize::from(call(&channel).await.is_err());
    }
    assert_eq!(good_seen.calls().len(), 4 - failed);
    assert!(failed < 4);
    assert!(bad_seen.calls().is_empty(), "the other CA is not trusted");
}

#[tokio::test]
async fn a_token_stays_off_the_plaintext_endpoint_of_a_mixed_list() {
    let (plain, plain_seen) = serve(false).await;
    let (tls, tls_seen) = serve(true).await;
    let channel = Endpoint::balance_list(
        [endpoint(&plain), secure(&tls, &trust(CA))],
        ChannelConfig::new(),
    )
    .await
    .expect("channel");
    assert_eq!(channel.scheme(), "http");
    for _ in 0..2 {
        call(&channel).await.expect("no token, no problem");
    }
    assert_eq!(plain_seen.calls(), ["http none"]);
    assert_eq!(tls_seen.calls(), ["https none"]);

    let channel = channel.call_credentials(BearerCredentials::fixed("secret"));
    let mut refused = 0;
    for _ in 0..4 {
        if let Err(status) = call(&channel).await {
            assert_eq!(status.code(), Code::Unauthenticated);
            refused += 1;
        }
    }
    assert_eq!(refused, 2);
    assert!(plain_seen.calls().is_empty());
    assert_eq!(tls_seen.calls(), ["https Bearer secret"; 2]);
}

#[tokio::test]
async fn a_changed_tls_setting_reconnects_and_a_clone_does_not() {
    let (uri, seen) = serve(true).await;
    let tls = trust(CA);
    let (channel, mut set) = Endpoint::balance_keyed(ChannelConfig::new())
        .await
        .expect("channel");
    set.insert("a", secure(&uri, &tls)).expect("insert");
    wait_for(|| async { call(&channel).await.is_ok() }).await;
    set.insert("a", secure(&uri, &tls)).expect("same");
    for _ in 0..20 {
        call(&channel).await.expect("served");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(seen.connections(), 1);

    set.insert("a", secure(&uri, &trust(CA))).expect("changed");
    wait_for(|| async {
        call(&channel).await.expect("served");
        seen.connections() == 2
    })
    .await;
}

async fn wait_for<F: Future<Output = bool>>(mut done: impl FnMut() -> F) {
    for _ in 0..400 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition never held");
}

#[tokio::test]
async fn a_tls_channel_does_not_take_a_plaintext_endpoint_later() {
    let (tls, tls_seen) = serve(true).await;
    let (plain, plain_seen) = serve(false).await;
    let secure = secure(&tls, &trust(CA));
    let (publish, updates) = tokio::sync::watch::channel(vec![secure.clone()]);
    let channel = Endpoint::balance_channel(updates, ChannelConfig::new())
        .await
        .expect("channel");
    publish
        .send(vec![secure, endpoint(&plain)])
        .expect("receiver");
    for _ in 0..20 {
        call(&channel).await.expect("served");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(plain_seen.calls().is_empty());
    assert_eq!(tls_seen.calls(), ["https none"; 20]);
}

#[tokio::test]
async fn settings_that_an_endpoint_cannot_keep_are_refused() {
    let shared = ChannelConfig::new().connect_timeout(Duration::from_secs(3));
    let plain = || endpoint("http://127.0.0.1:9");
    let refused = [
        plain().tcp_nodelay(false),
        plain().user_agent("shop/1").expect("agent"),
    ];
    for endpoint in refused {
        let error = Endpoint::balance_list([endpoint], shared)
            .await
            .expect_err("refused");
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    let same = plain().connect_timeout(Duration::from_secs(3));
    Endpoint::balance_list([same], shared).await.expect("equal");
}

#[cfg(unix)]
#[tokio::test]
async fn unix_endpoints_take_turns() {
    let dir = std::env::temp_dir().join(format!("pbrs-balance-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("directory");
    let mut endpoints = Vec::new();
    let mut seen = Vec::new();
    for name in ["a", "b"] {
        let path = dir.join(name);
        let listener = tokio::net::UnixListener::bind(&path).expect("bind");
        let log = Seen::default();
        tokio::spawn(log.router().serve_unix_listener(listener));
        endpoints.push(endpoint(&format!("unix://{}", path.display())));
        seen.push(log);
    }
    let channel = Endpoint::balance_list(endpoints, ChannelConfig::new())
        .await
        .expect("channel");
    for _ in 0..4 {
        call(&channel).await.expect("served");
    }
    std::fs::remove_dir_all(&dir).expect("cleanup");
    for log in seen {
        assert_eq!(log.calls(), ["http none"; 2]);
    }
}
