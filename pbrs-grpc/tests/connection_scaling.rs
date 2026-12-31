//! More connections to one backend while its stream limit is reached
//! (gRFC A105), for direct channels and every load balancing policy.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_types,
    reason = "integration tests"
)]

mod common;

use common::{ServerGuard, reply, req};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::resolver::ResolverConfig;
use pbrs_grpc::{Channel, ChannelConfig, Code, Endpoint, Request, Response, Status};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio::task::{JoinHandle, JoinSet};

/// A server that holds each call until the test lets one go.
struct Peer {
    addr: SocketAddr,
    seen: Arc<Seen>,
    _guard: ServerGuard,
}

#[derive(Default)]
struct Seen {
    accepted: AtomicUsize,
    open: watch::Sender<usize>,
    active: watch::Sender<usize>,
    order: std::sync::Mutex<Vec<String>>,
    finish: Finish,
    /// Dropping the oldest entry closes that connection.
    links: std::sync::Mutex<Vec<JoinHandle<()>>>,
}

struct Finish(Semaphore);

impl Default for Finish {
    fn default() -> Self {
        Self(Semaphore::new(0))
    }
}

struct Hold(Arc<Seen>);

struct Count(watch::Sender<usize>);

impl Count {
    fn up(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|n| *n += 1);
        Self(count.clone())
    }
}

impl Drop for Count {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

impl Greeter for Hold {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let _active = Count::up(&self.0.active);
        let name = request.get_ref().name().to_string();
        self.0.order.lock().unwrap().push(name);
        self.0.finish.0.acquire().await.unwrap().forget();
        Ok(Response::new(reply("done".to_owned())))
    }
}

impl Peer {
    async fn start(streams: u32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Seen::default());
        let state = Arc::clone(&seen);
        let guard = ServerGuard(tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                state.accepted.fetch_add(1, SeqCst);
                let open = Count::up(&state.open);
                let server =
                    GreeterServer::new(Hold(Arc::clone(&state))).max_concurrent_streams(streams);
                let link = tokio::spawn(async move {
                    let _open = open;
                    server.serve_connection(stream).await.ok();
                });
                state.links.lock().unwrap().push(link);
            }
        }));
        Self {
            addr,
            seen,
            _guard: guard,
        }
    }

    fn accepted(&self) -> usize {
        self.seen.accepted.load(SeqCst)
    }

    async fn active(&self, n: usize) {
        reach(&self.seen.active, n, "active calls").await;
    }

    async fn open(&self, n: usize) {
        reach(&self.seen.open, n, "open connections").await;
    }

    fn finish(&self, calls: usize) {
        self.seen.finish.0.add_permits(calls);
    }

    fn cut(&self, link: usize) {
        self.seen.links.lock().unwrap().get(link).unwrap().abort();
    }
}

async fn reach(count: &watch::Sender<usize>, n: usize, what: &str) {
    let mut count = count.subscribe();
    let reached = tokio::time::timeout(Duration::from_secs(10), count.wait_for(|now| *now == n));
    if reached.await.is_err() {
        panic!("wanted {n} {what}, have {}", *count.borrow());
    }
}

/// Long enough for a call or dial that should not happen to show itself.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

type Calls = JoinSet<Result<(), Status>>;

fn call(calls: &mut Calls, channel: &Channel, name: &str) {
    let client = GreeterClient::new(channel.clone());
    let mut request = Request::new(req(name));
    request.metadata_mut().set("x-key", "one").unwrap();
    calls.spawn(async move { client.say_hello(request).await.map(drop) });
}

fn start(channel: &Channel, n: usize) -> Calls {
    let mut calls = Calls::new();
    for _ in 0..n {
        call(&mut calls, channel, "ada");
    }
    calls
}

async fn all_ok(mut calls: Calls) {
    while let Some(result) = calls.join_next().await {
        if let Err(status) = result.unwrap() {
            panic!("{:?}: {}", status.code(), status.message());
        }
    }
}

fn scaled(n: u32) -> ChannelConfig {
    ChannelConfig::new().max_connections_per_subchannel(n)
}

async fn resolved(addr: SocketAddr, policy: &str, config: ChannelConfig) -> Channel {
    let resolver = ResolverConfig::static_only()
        .with_default_service_config(&format!(r#"{{"loadBalancingConfig":[{policy}]}}"#));
    Channel::connect_uri_with(&format!("ipv4:{addr}"), config, resolver)
        .await
        .expect("channel")
}

const POLICIES: &[&str] = &[
    r#"{"pick_first":{}}"#,
    r#"{"round_robin":{}}"#,
    r#"{"weighted_round_robin":{}}"#,
    r#"{"ring_hash":{"minRingSize":10,"requestHashHeader":"x-key"}}"#,
    r#"{"least_request":{"choiceCount":2}}"#,
    r#"{"outlier_detection":{"childPolicy":[{"round_robin":{}}]}}"#,
];

/// Make one call. Two calls that arrive first can dial a connection each, and
/// one of those is dropped again.
async fn warm(peer: &Peer, channel: &Channel) {
    peer.finish(1);
    all_ok(start(channel, 1)).await;
    peer.open(1).await;
}

/// Seven calls against two streams per connection and three connections.
async fn scales(peer: &Peer, channel: &Channel, what: &str) {
    if what != "pool of two" {
        warm(peer, channel).await;
    }
    let calls = start(channel, 7);
    peer.active(6).await;
    settle().await;
    assert_eq!(peer.accepted(), 3, "{what}: the cap holds");
    assert_eq!(*peer.seen.active.borrow(), 6, "{what}: one call waits");
    peer.finish(1);
    peer.active(6).await;
    peer.finish(6);
    all_ok(calls).await;
    assert_eq!(peer.accepted(), 3, "{what}: finished calls make room");
    // What was opened is used again.
    let calls = start(channel, 6);
    peer.active(6).await;
    peer.finish(6);
    all_ok(calls).await;
    assert_eq!(peer.accepted(), 3, "{what}: connections are reused");
}

#[tokio::test]
async fn direct_channels_scale() {
    let peer = Peer::start(2).await;
    let channel = Channel::connect_with(peer.addr, scaled(3)).await.unwrap();
    scales(&peer, &channel, "eager").await;

    let peer = Peer::start(2).await;
    let channel = Channel::connect_lazy_with(peer.addr, scaled(3)).unwrap();
    scales(&peer, &channel, "lazy").await;

    let peer = Peer::start(2).await;
    let channel = Channel::connect_with(peer.addr, scaled(3).connections(2))
        .await
        .unwrap();
    scales(&peer, &channel, "pool of two").await;
}

#[tokio::test]
async fn every_policy_scales() {
    for policy in POLICIES {
        let peer = Peer::start(2).await;
        let channel = resolved(peer.addr, policy, scaled(3)).await;
        scales(&peer, &channel, policy).await;
    }
    let peer = Peer::start(2).await;
    let endpoint = Endpoint::from_shared(format!("http://{}", peer.addr)).unwrap();
    let channel = Endpoint::balance_list([endpoint], scaled(3)).await.unwrap();
    scales(&peer, &channel, "balance_list").await;
}

#[tokio::test]
async fn one_connection_is_the_default() {
    for policy in POLICIES {
        let peer = Peer::start(2).await;
        let channel = resolved(peer.addr, policy, ChannelConfig::new()).await;
        warm(&peer, &channel).await;
        let calls = start(&channel, 5);
        peer.active(2).await;
        settle().await;
        assert_eq!(peer.accepted(), 1, "{policy}");
        peer.finish(5);
        all_ok(calls).await;
    }
}

#[tokio::test]
async fn the_service_config_sets_the_number_and_the_channel_limits_it() {
    let doc = r#"{"loadBalancingConfig":[{"round_robin":{}}],
        "connectionScaling":{"maxConnectionsPerSubchannel":50}}"#;
    let peer = Peer::start(1).await;
    let channel = Channel::connect_uri_with(
        &format!("ipv4:{}", peer.addr),
        ChannelConfig::new().max_connections_per_subchannel_limit(4),
        ResolverConfig::static_only().with_default_service_config(doc),
    )
    .await
    .unwrap();
    warm(&peer, &channel).await;
    let calls = start(&channel, 6);
    peer.active(4).await;
    settle().await;
    assert_eq!(peer.accepted(), 4);
    peer.finish(6);
    all_ok(calls).await;
}

#[tokio::test]
async fn added_connections_close_when_idle() {
    let peers = [Peer::start(1).await, Peer::start(1).await];
    let [direct, balanced] = &peers;
    let config = scaled(4).max_connection_idle(Duration::from_millis(300));
    let channels = [
        Channel::connect_with(direct.addr, config).await.unwrap(),
        resolved(balanced.addr, r#"{"round_robin":{}}"#, config).await,
    ];
    for (peer, channel) in peers.iter().zip(&channels) {
        let calls = start(channel, 4);
        peer.active(4).await;
        peer.open(4).await;
        // One call stays. Its connection must too.
        peer.finish(3);
        peer.active(1).await;
        peer.open(1).await;
        assert_eq!(*peer.seen.active.borrow(), 1);
        peer.finish(1);
        all_ok(calls).await;
        let calls = start(channel, 2);
        peer.active(2).await;
        peer.finish(2);
        all_ok(calls).await;
    }
}

#[tokio::test]
async fn an_added_connection_takes_over_when_the_first_one_dies() {
    for policy in POLICIES {
        let peer = Peer::start(1).await;
        let channel = resolved(peer.addr, policy, scaled(2)).await;
        warm(&peer, &channel).await;
        let mut calls = start(&channel, 2);
        peer.active(2).await;
        peer.cut(0);
        let lost = calls.join_next().await.unwrap().unwrap().unwrap_err();
        assert_eq!(lost.code(), Code::Unavailable, "{policy}");
        peer.active(1).await;
        peer.finish(1);
        all_ok(calls).await;
        let calls = start(&channel, 1);
        peer.active(1).await;
        peer.finish(1);
        all_ok(calls).await;
        assert_eq!(peer.accepted(), 2, "{policy}: no redial");
    }
}

#[tokio::test]
async fn waiting_calls_run_in_order_and_can_give_up() {
    let peer = Peer::start(1).await;
    let channel = Channel::connect_with(peer.addr, scaled(2)).await.unwrap();
    let mut calls = start(&channel, 2);
    peer.active(2).await;
    let names = ["a", "b", "c", "d", "e"];
    let mut gone = Calls::new();
    for name in names {
        let into = if name == "b" { &mut gone } else { &mut calls };
        call(into, &channel, name);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    gone.shutdown().await;
    for _ in 0..4 {
        peer.finish(1);
        settle().await;
    }
    peer.finish(2);
    all_ok(calls).await;
    let order = peer.seen.order.lock().unwrap().clone();
    assert_eq!(order, ["ada", "ada", "a", "c", "d", "e"]);
}

#[tokio::test]
async fn a_waiting_call_keeps_its_deadline() {
    let peer = Peer::start(1).await;
    let channel = Channel::connect_with(peer.addr, scaled(2)).await.unwrap();
    let calls = start(&channel, 2);
    peer.active(2).await;
    let client = GreeterClient::new(channel.clone());
    let mut request = Request::new(req("late"));
    request.set_timeout(Duration::from_millis(100));
    let status = client.say_hello(request).await.unwrap_err();
    assert_eq!(status.code(), Code::DeadlineExceeded);
    peer.finish(2);
    all_ok(calls).await;
}

#[tokio::test]
async fn dropping_the_channel_closes_every_connection() {
    let peer = Peer::start(1).await;
    let channel = resolved(peer.addr, r#"{"pick_first":{}}"#, scaled(3)).await;
    let calls = start(&channel, 3);
    peer.active(3).await;
    drop(channel);
    peer.finish(3);
    all_ok(calls).await;
    peer.open(0).await;
}
