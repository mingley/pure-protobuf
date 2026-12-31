//! Resolvers and load balancing policies written outside the crate.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_types,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{ServerGuard, req, reserve_loopback, serve};
use pbrs_grpc::hello::{Greeter, GreeterClient, HelloReply, HelloRequest};
use pbrs_grpc::lb::{
    EndpointPicker, LbPolicyFactory, LoadBalancer, PickContext, PickResult,
    register_lb_policy_factory,
};
use pbrs_grpc::resolver::{
    BuiltResolver, DnsConfig, DnsLookup, ParsedTarget, Resolution, ResolvedAddress,
    ResolvedEndpoint, ResolverConfig, ResolverFactory, parse_target_uri, register_resolver_factory,
};
use pbrs_grpc::{Channel, Code, Request, Response, ServerConfig, Status, Streaming};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// Replies with its tag and the authority it saw. Rejects the name "fail"
/// and never answers "hang".
struct Tagged(&'static str);

impl Greeter for Tagged {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name().to_string();
        match name.as_str() {
            "fail" => return Err(Status::not_found("asked to")),
            "hang" => std::future::pending::<()>().await,
            _ => {}
        }
        let authority = request.authority().unwrap_or_default();
        Ok(Response::new(common::reply(format!(
            "{}@{authority}",
            self.0
        ))))
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let (tx, stream) = Streaming::channel(1);
        tx.send(common::reply(self.0)).await?;
        Ok(Response::new(stream))
    }
}

async fn backend(tag: &'static str) -> (SocketAddr, ServerGuard) {
    serve(Tagged(tag), ServerConfig::default())
        .await
        .expect("serve")
}

fn addresses(list: &[SocketAddr]) -> Resolution {
    Resolution::new(list.iter().copied().map(ResolvedAddress::Tcp).collect(), 0)
}

type Building<'a> = Pin<Box<dyn Future<Output = Result<BuiltResolver, Status>> + Send + 'a>>;

/// Serves whatever the test last put in `answers`.
struct Table {
    scheme: &'static str,
    answers: watch::Receiver<Vec<SocketAddr>>,
    seen: Arc<Mutex<Option<ParsedTarget>>>,
}

impl ResolverFactory for Table {
    fn scheme(&self) -> &str {
        self.scheme
    }

    fn build(&self, target: &ParsedTarget, _: &ResolverConfig) -> Building<'_> {
        *self.seen.lock().unwrap() = Some(target.clone());
        let mut answers = self.answers.clone();
        Box::pin(async move {
            let initial = addresses(&answers.borrow_and_update());
            Ok(BuiltResolver::spawn(initial, move |updates| async move {
                while answers.changed().await.is_ok() {
                    updates.publish(addresses(&answers.borrow_and_update()));
                }
            }))
        })
    }
}

async fn say(client: &GreeterClient, name: &str) -> Result<String, Status> {
    let mut request = Request::new(req(name));
    request.set_timeout(Duration::from_secs(10));
    let reply = client.say_hello(request).await?;
    Ok(reply.get_ref().message().to_string())
}

async fn eventually(mut probe: impl AsyncFnMut() -> bool) {
    for _ in 0..500 {
        if probe().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition was not met in time");
}

#[tokio::test]
async fn a_custom_resolver_supplies_and_replaces_addresses() {
    let (one, _one) = backend("one").await;
    let (two, _two) = backend("two").await;
    let (answers, receiver) = watch::channel(vec![one]);
    let seen = Arc::new(Mutex::new(None));
    let config = ResolverConfig::static_only().with_resolver(Arc::new(Table {
        scheme: "Table",
        answers: receiver,
        seen: Arc::clone(&seen),
    }));
    let channel = Channel::connect_uri("table://directory:1/prod/greeter", config)
        .await
        .expect("connect");
    let target = seen.lock().unwrap().clone().expect("built");
    assert_eq!(target.scheme, "table");
    assert_eq!(target.uri_authority(), "directory:1");
    assert_eq!(target.endpoint(), "prod/greeter");
    let client = GreeterClient::new(channel);
    assert_eq!(say(&client, "a").await.expect("call"), "one@greeter");
    answers.send_replace(vec![two]);
    eventually(async || {
        say(&client, "a")
            .await
            .is_ok_and(|tag| tag == "two@greeter")
    })
    .await;
}

#[tokio::test]
async fn a_registered_resolver_serves_every_channel() {
    let (one, _one) = backend("one").await;
    assert!(parse_target_uri("registered:x").is_err());
    register_resolver_factory(Arc::new(Table {
        scheme: "registered",
        answers: watch::channel(vec![one]).1,
        seen: Arc::default(),
    }));
    assert_eq!(parse_target_uri("registered:x").unwrap().authority(), "x");
    let channel = Channel::connect_uri("registered:greeter", ResolverConfig::static_only())
        .await
        .expect("connect");
    let client = GreeterClient::new(channel);
    assert_eq!(say(&client, "a").await.expect("call"), "one@greeter");
}

/// Answers with a dead address until it is asked to look again.
struct Stale {
    dead: SocketAddr,
    live: SocketAddr,
}

impl ResolverFactory for Stale {
    fn scheme(&self) -> &str {
        "stale"
    }

    fn authority(&self, _: &ParsedTarget) -> String {
        "chosen.example".to_owned()
    }

    fn build(&self, _: &ParsedTarget, _: &ResolverConfig) -> Building<'_> {
        let (dead, live) = (self.dead, self.live);
        Box::pin(async move {
            Ok(BuiltResolver::spawn(
                addresses(&[dead]),
                move |updates| async move {
                    updates.refresh_requested().await;
                    updates.publish(addresses(&[live]));
                    std::future::pending().await
                },
            ))
        })
    }
}

#[tokio::test]
async fn a_failed_connection_asks_the_resolver_again() {
    let dead = reserve_loopback();
    let (live, _live) = backend("live").await;
    let config = ResolverConfig::static_only().with_resolver(Arc::new(Stale {
        dead: dead.addr(),
        live,
    }));
    let channel = Channel::connect_uri("stale:x", config).await.expect("ok");
    let client = GreeterClient::new(channel.wait_for_ready());
    assert_eq!(
        say(&client, "a").await.expect("call"),
        "live@chosen.example"
    );
}

struct StaleDns {
    first: SocketAddr,
    then: SocketAddr,
    lookups: AtomicUsize,
}

impl DnsLookup for StaleDns {
    fn lookup(
        &self,
        _: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, io::Error>> + Send + '_>> {
        let first = self.lookups.fetch_add(1, Ordering::SeqCst) == 0;
        let answer = if first { self.first } else { self.then };
        Box::pin(async move { Ok(vec![answer]) })
    }
}

#[tokio::test]
async fn a_failed_connection_brings_the_dns_refresh_forward() {
    let dead = reserve_loopback();
    let (live, _live) = backend("live").await;
    let dns = Arc::new(StaleDns {
        first: dead.addr(),
        then: live,
        lookups: AtomicUsize::new(0),
    });
    let hour = Duration::from_secs(3600);
    let soon = Duration::from_millis(50);
    let bounds = DnsConfig::new(soon, hour, hour, soon, soon, Duration::ZERO).expect("bounds");
    let config = ResolverConfig::with_dns_provider(bounds, Arc::<StaleDns>::clone(&dns));
    let channel = Channel::connect_uri("dns:///localhost:1", config)
        .await
        .expect("connect");
    let client = GreeterClient::new(channel.wait_for_ready());
    assert_eq!(say(&client, "a").await.expect("call"), "live@localhost:1");
    // Working connections leave the schedule alone.
    tokio::time::sleep(soon * 4).await;
    assert!(dns.lookups.load(Ordering::SeqCst) <= 3);
}

/// Routes by the `x-to` header or else to the endpoint with the fewest calls,
/// and records how attempts end.
#[derive(Default)]
struct Steer {
    active: Arc<AtomicUsize>,
    ended: Arc<Mutex<Vec<Option<Code>>>>,
    sizes: Arc<Mutex<Vec<usize>>>,
    paths: Arc<Mutex<Vec<String>>>,
}

struct SteerPicker {
    endpoints: Vec<ResolvedEndpoint>,
    policy: Steer,
}

impl Steer {
    fn share(&self) -> Self {
        Self {
            active: Arc::clone(&self.active),
            ended: Arc::clone(&self.ended),
            sizes: Arc::clone(&self.sizes),
            paths: Arc::clone(&self.paths),
        }
    }
}

impl LoadBalancer for Steer {
    fn picker(&self, endpoints: &[ResolvedEndpoint]) -> Box<dyn EndpointPicker> {
        self.sizes.lock().unwrap().push(endpoints.len());
        Box::new(SteerPicker {
            endpoints: endpoints.to_vec(),
            policy: self.share(),
        })
    }
}

impl EndpointPicker for SteerPicker {
    fn pick(&self, call: &PickContext<'_>) -> PickResult {
        self.policy
            .paths
            .lock()
            .unwrap()
            .push(call.path().to_owned());
        let metadata = call.metadata();
        let index = match metadata.get("x-to") {
            Some("nowhere") => return PickResult::fail(Status::permission_denied("nowhere")),
            Some("outside") => 99,
            Some("wait") => return PickResult::wait(),
            Some(port) => {
                let to = |e: &ResolvedEndpoint| matches!(e.address, ResolvedAddress::Tcp(at) if at.port().to_string() == port);
                match self.endpoints.iter().position(to) {
                    Some(index) => index,
                    None => return PickResult::fail(Status::not_found("no such port")),
                }
            }
            None => 0,
        };
        let (active, ended) = (
            Arc::clone(&self.policy.active),
            Arc::clone(&self.policy.ended),
        );
        active.fetch_add(1, Ordering::SeqCst);
        PickResult::endpoint_with(index, move |outcome| {
            active.fetch_sub(1, Ordering::SeqCst);
            ended.lock().unwrap().push(outcome.code());
        })
    }
}

struct SteerFactory(&'static str, Steer);

impl LbPolicyFactory for SteerFactory {
    fn name(&self) -> &str {
        self.0
    }

    fn build(&self, options: &str) -> Option<Result<Arc<dyn LoadBalancer>, Status>> {
        Some(if options.contains("bad") {
            Err(Status::invalid_argument("bad steer options"))
        } else {
            Ok(Arc::new(self.1.share()))
        })
    }
}

fn register(name: &'static str) -> Steer {
    let steer = Steer::default();
    register_lb_policy_factory(Arc::new(SteerFactory(name, steer.share())));
    steer
}

async fn balanced(addresses: &[SocketAddr], policy: &str) -> Result<GreeterClient, Status> {
    let config = ResolverConfig::static_only()
        .with_default_service_config(&format!(r#"{{"loadBalancingConfig": [{policy}]}}"#));
    let list: Vec<_> = addresses.iter().map(ToString::to_string).collect();
    let channel = Channel::connect_uri(&format!("ipv4:{}", list.join(",")), config).await?;
    Ok(GreeterClient::new(channel))
}

async fn steer(client: &GreeterClient, name: &str, to: &str) -> Result<String, Status> {
    let mut request = Request::new(req(name));
    request.metadata_mut().insert("x-to", to).unwrap();
    let reply = client.say_hello(request).await?;
    let text = reply.get_ref().message().to_string();
    Ok(text.split('@').next().unwrap_or_default().to_owned())
}

#[tokio::test]
async fn a_custom_policy_routes_calls_and_learns_how_they_end() {
    let (one, _one) = backend("one").await;
    let (two, _two) = backend("two").await;
    let state = register("steer_calls");
    // The policy works as a child too.
    for policy in [
        r#"{"steer_calls": {}}"#,
        r#"{"outlier_detection": {"childPolicy": [{"steer_calls": {}}]}}"#,
        r#"{"priority": {"children": {"p": {"config": [{"steer_calls": {}}]}}, "priorities": ["p"]}}"#,
    ] {
        state.ended.lock().unwrap().clear();
        state.paths.lock().unwrap().clear();
        let client = balanced(&[one, two], policy).await.expect("connect");
        for (port, tag) in [
            (one.port(), "one"),
            (two.port(), "two"),
            (one.port(), "one"),
        ] {
            let reply = steer(&client, "a", &port.to_string()).await;
            assert_eq!(reply.expect("call"), tag);
        }
        let port = two.port().to_string();
        assert_eq!(
            steer(&client, "fail", &port).await.unwrap_err().code(),
            Code::NotFound
        );
        let hang = steer(&client, "hang", &port);
        tokio::time::timeout(Duration::from_millis(100), hang)
            .await
            .expect_err("still running");
        let mut stream = client
            .server_hello(Request::new(req("a")))
            .await
            .expect("stream")
            .into_inner();
        assert_eq!(state.active.load(Ordering::SeqCst), 1);
        while stream.message().await.expect("message").is_some() {}
        eventually(async || state.active.load(Ordering::SeqCst) == 0).await;
        let ok = Some(Code::Ok);
        assert_eq!(
            *state.ended.lock().unwrap(),
            [ok, ok, ok, Some(Code::NotFound), None, ok]
        );
        assert_eq!(
            state.paths.lock().unwrap().last().unwrap(),
            "/helloworld.Greeter/ServerHello"
        );
    }
}

#[tokio::test]
async fn a_custom_policy_only_sees_endpoints_that_can_take_calls() {
    let dead = reserve_loopback();
    let (live, _live) = backend("live").await;
    let state = register("steer_ready");
    let client = balanced(&[dead.addr(), live], r#"{"steer_ready": {}}"#)
        .await
        .expect("connect");
    // The policy picks the first endpoint, which cannot be reached.
    assert_eq!(
        say(&client, "a").await.unwrap_err().code(),
        Code::Unavailable
    );
    assert!(say(&client, "a").await.expect("call").starts_with("live"));
    assert_eq!(*state.sizes.lock().unwrap(), [2, 1]);
    assert_eq!(*state.ended.lock().unwrap(), [None, Some(Code::Ok)]);
    // The failed endpoint comes back after its delay.
    let _server = common::serve_on(dead.listen(), Tagged("back"), ServerConfig::default());
    eventually(async || say(&client, "a").await.is_ok_and(|r| r.starts_with("back"))).await;
}

#[tokio::test]
async fn a_custom_policy_can_refuse_calls_and_options() {
    let (one, _one) = backend("one").await;
    register("steer_refuse");
    let client = balanced(&[one], r#"{"steer_refuse": {}}"#).await.unwrap();
    for (to, code) in [
        ("nowhere", Code::PermissionDenied),
        ("wait", Code::Unavailable),
        ("outside", Code::Internal),
    ] {
        assert_eq!(steer(&client, "a", to).await.unwrap_err().code(), code);
    }
    let error = balanced(&[one], r#"{"steer_refuse": {"bad": 1}}"#)
        .await
        .unwrap_err();
    assert!(error.message().contains("bad steer options"), "{error}");
    // An unknown policy is skipped.
    let client = balanced(&[one], r#"{"nobody": {}}, {"steer_refuse": {}}"#)
        .await
        .unwrap();
    assert!(say(&client, "a").await.is_ok());
}

/// Serves whatever endpoints the test last put in the channel.
struct Endpoints(watch::Receiver<Resolution>);

impl ResolverFactory for Endpoints {
    fn scheme(&self) -> &str {
        "endpoints"
    }

    fn build(&self, _: &ParsedTarget, _: &ResolverConfig) -> Building<'_> {
        let mut answers = self.0.clone();
        Box::pin(async move {
            let initial = answers.borrow_and_update().clone();
            Ok(BuiltResolver::spawn(initial, move |updates| async move {
                while answers.changed().await.is_ok() {
                    updates.publish(answers.borrow_and_update().clone());
                }
            }))
        })
    }
}

#[tokio::test]
async fn an_endpoint_has_several_addresses() {
    for policy in ["round_robin", "pick_first", "least_request_experimental"] {
        let dead = reserve_loopback();
        let (one, one_guard) = backend("one").await;
        let (two, _two) = backend("two").await;
        let (other, _other) = backend("other").await;
        let resolution = |alternates: &[SocketAddr], extra: Option<SocketAddr>| {
            let mut first = ResolvedEndpoint::new(ResolvedAddress::Tcp(dead.addr()));
            for address in alternates {
                first = first.with_alternate(ResolvedAddress::Tcp(*address));
            }
            let extra = extra.map(|address| ResolvedEndpoint::new(ResolvedAddress::Tcp(address)));
            let config = format!(r#"{{"loadBalancingConfig": [{{"{policy}": {{}}}}]}}"#);
            Resolution::from_endpoints([first].into_iter().chain(extra).collect(), 0)
                .with_service_config(Some(config))
        };
        let (answers, receiver) = watch::channel(resolution(&[one, two], None));
        let config = ResolverConfig::static_only().with_resolver(Arc::new(Endpoints(receiver)));
        let channel = Channel::connect_uri("endpoints:x", config)
            .await
            .expect("connect");
        let client = GreeterClient::new(channel);
        for _ in 0..4 {
            assert_eq!(say(&client, "a").await.expect(policy), "one@x", "{policy}");
        }
        // Losing an address that is not in use changes nothing.
        answers.send_replace(resolution(&[one], None));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(say(&client, "a").await.expect(policy), "one@x", "{policy}");
        // Losing the one in use moves the connection.
        answers.send_replace(resolution(&[two], None));
        eventually(async || say(&client, "a").await.is_ok_and(|tag| tag == "two@x")).await;
        assert_eq!(say(&client, "a").await.expect(policy), "two@x", "{policy}");

        // Endpoints share the calls, whatever their number of addresses.
        if policy == "round_robin" {
            answers.send_replace(resolution(&[two, one], Some(other)));
            eventually(async || say(&client, "a").await.is_ok_and(|tag| tag == "other@x")).await;
            let mut others = 0;
            for _ in 0..8 {
                others += usize::from(say(&client, "a").await.expect("call") == "other@x");
            }
            assert_eq!(others, 4);
        }
        drop(one_guard);
    }
}
