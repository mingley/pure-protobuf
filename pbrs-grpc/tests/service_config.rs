//! Service config through resolvers (A2/A21) and LB selection (A24).
//!
//! DNS TXT documents adopt onto resolver-managed channels: an invalid
//! initial document fails the channel, invalid updates keep the last
//! good document, and valid updates apply live (observed through
//! retry behavior). `loadBalancingConfig` selects the first
//! registered policy in preference order.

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

use common::{ServerGuard, req};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::lb::{LbPolicyFactory, register_lb_policy_factory, select_lb_policy};
use pbrs_grpc::resolver::{
    DnsConfig, DnsLookup, ResolverConfig, TxtLookup, parse_target_uri, resolver_for,
};
use pbrs_grpc::{
    Channel, Code, LbPolicyConfig, MethodName, Request, Response, RetryPolicy, ServerConfig,
    ServiceConfig, Status, Streaming,
};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Barrier;

/// Retry three attempts on UNAVAILABLE, for every method.
const RETRY_DOC: &str = r#"{
    "methodConfig": [{
        "name": [],
        "retryPolicy": {
            "maxAttempts": 3,
            "initialBackoff": "0.001s",
            "maxBackoff": "0.005s",
            "backoffMultiplier": 1.0,
            "retryableStatusCodes": ["UNAVAILABLE"]
        }
    }]
}"#;

/// No retry anywhere.
const PLAIN_DOC: &str = r#"{"methodConfig": []}"#;

/// Always-UNAVAILABLE Greeter that counts handler executions.
struct Flaky {
    attempts: Arc<AtomicUsize>,
}

impl Greeter for Flaky {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let mut status = Status::unavailable("flaky");
        if request.get_ref().name().as_bytes() == b"single debit" {
            status.set_retry_pushback(pbrs_grpc::Pushback::DoNotRetry);
        }
        Err(status)
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let (sender, stream) = Streaming::channel(2);
        sender.send(HelloReply::new()).await?;
        if request.get_ref().name().as_bytes() == b"held failure" {
            sender.fail(Status::deadline_exceeded()).await;
        }
        Ok(Response::new(stream))
    }
}

/// Scripted A answers repeating the last one.
struct ScriptA {
    steps: tokio::sync::Mutex<Vec<Vec<SocketAddr>>>,
}

impl DnsLookup for ScriptA {
    fn lookup(
        &self,
        _host: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, io::Error>> + Send + '_>> {
        Box::pin(async move {
            let mut steps = self.steps.lock().await;
            if steps.len() > 1 {
                Ok(steps.remove(0))
            } else {
                Ok(steps.first().cloned().unwrap_or_default())
            }
        })
    }
}

/// TXT cell the test rewrites between refreshes.
enum TxtOutcome {
    Doc(String),
    Garbage,
    Fail,
}

struct CellTxt {
    current: tokio::sync::Mutex<TxtOutcome>,
}

impl TxtLookup for CellTxt {
    fn fetch_txt(
        &self,
        _name: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, io::Error>> + Send + '_>> {
        Box::pin(async move {
            match &*self.current.lock().await {
                TxtOutcome::Doc(doc) => Ok(vec![doc.to_owned()]),
                TxtOutcome::Garbage => Ok(vec!["{not json".to_owned()]),
                TxtOutcome::Fail => Err(io::Error::other("scripted txt failure")),
            }
        })
    }
}

fn bounds() -> DnsConfig {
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

async fn bind() -> (SocketAddr, TcpListener) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    (addr, listener)
}

fn has_retry(doc: &ServiceConfig) -> bool {
    doc.method_config("helloworld.Greeter", "SayHello")
        .is_some_and(|m| m.retry_policy.is_some())
}

async fn wait_for_retry(channel: &Channel, want: bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let got = channel.service_config_doc().is_some_and(|d| has_retry(&d));
        if got == want {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "retry adoption stuck at {got}, want {want}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn snapshot_carries_txt_document() {
    let txt = Arc::new(CellTxt {
        current: tokio::sync::Mutex::new(TxtOutcome::Doc(RETRY_DOC.into())),
    });
    let a = Arc::new(ScriptA {
        steps: tokio::sync::Mutex::new(vec![vec!["10.9.9.9:443".parse().expect("addr")]]),
    });
    let config = ResolverConfig::with_dns_provider(bounds(), a).with_txt_provider(txt.clone());
    let target = parse_target_uri("dns:///cfg.invalid:443").expect("target");
    let built = resolver_for(&target, &config).await.expect("dns");
    assert_eq!(built.initial.service_config(), Some(RETRY_DOC));
}

#[tokio::test]
async fn invalid_initial_config_fails_the_channel() {
    let txt = Arc::new(CellTxt {
        current: tokio::sync::Mutex::new(TxtOutcome::Garbage),
    });
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Flaky {
            attempts: Arc::new(AtomicUsize::new(0)),
        })
        .serve_listener(listener)
        .await
        .ok();
    });
    let _guard = ServerGuard(handle);
    let a = Arc::new(ScriptA {
        steps: tokio::sync::Mutex::new(vec![vec![addr]]),
    });
    let config = ResolverConfig::with_dns_provider(bounds(), a).with_txt_provider(txt);
    let err = Channel::connect_uri("dns:///cfg.invalid:443", config)
        .await
        .expect_err("invalid initial config fails");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn resolver_update_with_unchanged_throttling_preserves_retry_budget() {
    const INITIAL: &str = r#"{
        "retryThrottling":{"maxTokens":4,"tokenRatio":1.0},
        "methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":3,"initialBackoff":"0.001s",
            "maxBackoff":"0.005s","backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]
    }"#;
    const UPDATED: &str = r#"{
        "retryThrottling":{"maxTokens":4,"tokenRatio":1.0},
        "methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":4,"initialBackoff":"0.001s",
            "maxBackoff":"0.005s","backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]
    }"#;
    let attempts = Arc::new(AtomicUsize::new(0));
    let (addr, _guard) = common::serve(
        Flaky {
            attempts: Arc::clone(&attempts),
        },
        ServerConfig::new(),
    )
    .await
    .expect("serve");
    let txt = Arc::new(CellTxt {
        current: tokio::sync::Mutex::new(TxtOutcome::Doc(INITIAL.into())),
    });
    let dns = Arc::new(ScriptA {
        steps: tokio::sync::Mutex::new(vec![vec![addr]]),
    });
    let resolver = ResolverConfig::with_dns_provider(bounds(), dns).with_txt_provider(txt.clone());
    let channel = Channel::connect_uri("dns:///cfg.invalid:443", resolver)
        .await
        .expect("channel");
    let client = GreeterClient::new(channel.clone());

    // Two qualifying failures take a four-token bucket down to its threshold.
    let err = client
        .say_hello(Request::new(req("before")))
        .await
        .expect_err("flaky");
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);

    *txt.current.lock().await = TxtOutcome::Doc(UPDATED.into());
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let adopted = channel.service_config_doc().is_some_and(|doc| {
                doc.method_config("helloworld.Greeter", "SayHello")
                    .and_then(|entry| entry.retry_policy.as_ref())
                    .is_some_and(|policy| policy.max_attempts == 4)
            });
            if adopted {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("updated attempt limit adopted");

    let err = client
        .say_hello(Request::new(req("after")))
        .await
        .expect_err("flaky");
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        3,
        "only the initial attempt is allowed"
    );
}

fn budget_doc(capacity: u32, ratio: u32, attempts: u32) -> String {
    // In-flight calls retain the status codes selected at their start.
    let codes = if attempts == 2 {
        vec!["UNAVAILABLE", "DEADLINE_EXCEEDED"]
    } else {
        vec!["UNAVAILABLE"]
    };
    serde_json::json!({
        "retryThrottling": {"maxTokens": capacity, "tokenRatio": ratio},
        "methodConfig": [{"name":[{}], "retryPolicy": {
            "maxAttempts": attempts, "initialBackoff":"0s", "maxBackoff":"0s",
            "backoffMultiplier":1, "retryableStatusCodes":codes
        }}]
    })
    .to_string()
}

async fn probe_attempts(client: &GreeterClient, attempts: &AtomicUsize, name: &str) -> usize {
    let before = attempts.load(Ordering::SeqCst);
    let status = client
        .say_hello(Request::new(req(name)))
        .await
        .expect_err("scripted UNAVAILABLE");
    assert_eq!(status.code(), Code::Unavailable);
    attempts.load(Ordering::SeqCst) - before
}

const BUDGET_TARGET: &str = "dns:///cfg.invalid:443";

async fn budget_channel(
    addr: SocketAddr,
    initial: String,
) -> (Channel, Arc<CellTxt>, ResolverConfig) {
    let txt = Arc::new(CellTxt {
        current: tokio::sync::Mutex::new(TxtOutcome::Doc(initial)),
    });
    let dns = Arc::new(ScriptA {
        steps: tokio::sync::Mutex::new(vec![vec![addr]]),
    });
    let resolver = ResolverConfig::with_dns_provider(bounds(), dns).with_txt_provider(txt.clone());
    let channel = Channel::connect_uri(BUDGET_TARGET, resolver.clone())
        .await
        .expect("initial channel");
    (channel, txt, resolver)
}

async fn update_budget(channel: &Channel, txt: &CellTxt, capacity: u32) {
    *txt.current.lock().await = TxtOutcome::Doc(budget_doc(capacity, 3, 3));
    while !channel.service_config_doc().is_some_and(|doc| {
        doc.method_config("helloworld.Greeter", "SayHello")
            .and_then(|m| m.retry_policy.as_ref())
            .is_some_and(|policy| policy.max_attempts == 3)
    }) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn check_delayed_settlement(old_capacity: u32, capacity: u32, old_ratio: u32, success: bool) {
    let attempts = Arc::new(AtomicUsize::new(0));
    let (addr, _guard) = common::serve(
        Flaky {
            attempts: attempts.clone(),
        },
        ServerConfig::new(),
    )
    .await
    .expect("serve");
    let (channel, txt, resolver) =
        budget_channel(addr, budget_doc(old_capacity, old_ratio, 2)).await;
    let client = GreeterClient::new(channel.clone());
    if success {
        // Each two-attempt call consumes two tokens. Stop at exactly half.
        for _ in 0..old_capacity / 4 {
            assert_eq!(probe_attempts(&client, &attempts, "prime").await, 2);
        }
    } else if capacity == 8 {
        assert_eq!(probe_attempts(&client, &attempts, "single debit").await, 1); // 4 → 3
    }
    let name = if success { "held OK" } else { "held failure" };
    let mut held = client
        .server_hello(Request::new(req(name)))
        .await
        .expect("old RPC headers")
        .into_inner();
    assert!(held.message().await.expect("first DATA").is_some());

    update_budget(&channel, &txt, capacity).await;
    if success {
        assert_eq!(
            probe_attempts(&client, &attempts, "before old OK").await,
            1,
            "depleted budget refilled during update"
        );
        let independent = GreeterClient::new(
            Channel::connect_uri(BUDGET_TARGET, resolver)
                .await
                .expect("independent channel"),
        );
        let fresh = if capacity == 8 { 3 } else { 2 };
        assert_eq!(
            probe_attempts(&independent, &attempts, "fresh").await,
            fresh,
            "separate channel starts full"
        );
        held.trailers().await.expect("old successful trailers");
        assert_eq!(
            probe_attempts(&client, &attempts, "after old OK").await,
            2,
            "old OK uses the new refund"
        );
    } else {
        let error = held.trailers().await.expect_err("old qualifying failure");
        assert_eq!(error.code(), Code::DeadlineExceeded);
        assert_eq!(
            probe_attempts(&client, &attempts, "after old failure").await,
            1,
            "old attempt debits the current balance"
        );
    }
}

// Hold only the first attempt of each old call. Separate gates force an
// order, or a single shared gate releases all replies after the refresh.
#[derive(Clone)]
struct HeldCalls {
    starts: Arc<AtomicUsize>,
    probes: Arc<AtomicUsize>,
    unavailable: Arc<AtomicUsize>,
    deadlines: Arc<AtomicUsize>,
    started: Arc<Barrier>,
    succeed: Arc<Barrier>,
    fail: Arc<Barrier>,
}

impl Greeter for HeldCalls {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let name = request.get_ref().name().as_bytes();
        match name {
            b"credit" => {
                self.started.wait().await;
                self.succeed.wait().await;
                Ok(Response::new(HelloReply::new()))
            }
            b"recover" => Ok(Response::new(HelloReply::new())),
            b"held deadline" | b"fresh deadline" => {
                if self.deadlines.fetch_add(1, Ordering::SeqCst) == 0 && name == b"held deadline" {
                    self.started.wait().await;
                    self.fail.wait().await;
                }
                Err(Status::deadline_exceeded())
            }
            b"held" => {
                if self.unavailable.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.started.wait().await;
                    self.fail.wait().await;
                }
                Err(Status::unavailable("scripted"))
            }
            _ => {
                self.probes.fetch_add(1, Ordering::SeqCst);
                Err(Status::unavailable("scripted"))
            }
        }
    }
}

async fn check_deadline(client: &GreeterClient, name: &str) {
    let status = client.say_hello(Request::new(req(name))).await.unwrap_err();
    assert_eq!(status.code(), Code::DeadlineExceeded);
}

enum ReplyOrder {
    CreditFirst,
    CreditThenDeadline,
    FailureFirst,
    Together,
    TogetherWithDeadline,
}

async fn overlap_budget_update(order: ReplyOrder) {
    let with_deadline = matches!(order, ReplyOrder::TogetherWithDeadline);
    let held = if with_deadline { 3 } else { 2 };
    let gate = |n| Arc::new(Barrier::new(n));
    let (succeed, fail) = match order {
        ReplyOrder::CreditFirst | ReplyOrder::CreditThenDeadline | ReplyOrder::FailureFirst => {
            (gate(2), gate(2))
        }
        ReplyOrder::Together | ReplyOrder::TogetherWithDeadline => {
            let release = gate(held + 1);
            (release.clone(), release)
        }
    };
    let peer = HeldCalls {
        starts: Arc::default(),
        probes: Arc::default(),
        unavailable: Arc::default(),
        deadlines: Arc::default(),
        started: gate(held + 1),
        succeed,
        fail,
    };
    let (addr, _guard) = common::serve(peer.clone(), ServerConfig::new())
        .await
        .unwrap();
    let (channel, txt, _) = budget_channel(addr, budget_doc(4, 1, 2)).await;
    let client = GreeterClient::new(channel.clone());
    assert_eq!(probe_attempts(&client, &peer.probes, "prime").await, 2);

    let caller = GreeterClient::new(channel.clone());
    let ok = tokio::spawn(async move { caller.say_hello(Request::new(req("credit"))).await });
    let caller = GreeterClient::new(channel.clone());
    let deadline_only = matches!(order, ReplyOrder::CreditThenDeadline);
    let error = tokio::spawn(async move {
        if deadline_only {
            check_deadline(&caller, "held deadline").await;
        } else {
            let status = caller
                .say_hello(Request::new(req("held")))
                .await
                .unwrap_err();
            assert_eq!(status.code(), Code::Unavailable);
        }
    });
    let deadline = with_deadline.then(|| {
        let caller = GreeterClient::new(channel.clone());
        tokio::spawn(async move { check_deadline(&caller, "held deadline").await })
    });

    peer.started.wait().await;
    // Two of four tokens become four of eight. Old calls retain their
    // two-attempt limit but now share a success credit of three.
    update_budget(&channel, &txt, 8).await;
    match order {
        ReplyOrder::CreditFirst | ReplyOrder::CreditThenDeadline => {
            peer.succeed.wait().await;
            ok.await.unwrap().unwrap();
            peer.fail.wait().await;
            error.await.unwrap();
        }
        ReplyOrder::FailureFirst => {
            peer.fail.wait().await;
            error.await.unwrap();
            peer.succeed.wait().await;
            ok.await.unwrap().unwrap();
        }
        ReplyOrder::Together | ReplyOrder::TogetherWithDeadline => {
            peer.succeed.wait().await;
            ok.await.unwrap().unwrap();
            error.await.unwrap();
        }
    }
    if let Some(deadline) = deadline {
        deadline.await.unwrap();
    }
    let unavailable = peer.unavailable.load(Ordering::SeqCst);
    let deadlines = peer.deadlines.load(Ordering::SeqCst);
    assert!(unavailable <= 2 && deadlines <= 2);

    // A single credit and one charge per failed attempt leave 7 minus
    // the held failures. The first probe always reaches or crosses four.
    let failures = unavailable + deadlines;
    let next = probe_attempts(&client, &peer.probes, "next").await;
    match order {
        ReplyOrder::CreditFirst => assert_eq!((unavailable, next), (2, 1)),
        ReplyOrder::CreditThenDeadline => assert_eq!((deadlines, next), (2, 1)),
        ReplyOrder::FailureFirst => assert_eq!((unavailable, next), (1, 2)),
        ReplyOrder::Together => assert_eq!(unavailable + next, 3),
        ReplyOrder::TogetherWithDeadline => assert_eq!(next, 1),
    }
    // Four tokens after the refresh plus two credits of three, minus
    // the four left at the threshold after this probe, means six charges.
    client
        .say_hello(Request::new(req("recover")))
        .await
        .unwrap();
    let recovered = probe_attempts(&client, &peer.probes, "after credit").await;
    assert_eq!(failures + next + recovered, 6);

    // Move from four to three, then six. With the new policy a deadline
    // costs nothing. A final probe sees two attempts, strictly between
    // the one and three it would get with a missing or extra token.
    assert_eq!(probe_attempts(&client, &peer.probes, "debit").await, 1);
    client
        .say_hello(Request::new(req("recover")))
        .await
        .unwrap();
    check_deadline(&client, "fresh deadline").await;
    assert_eq!(peer.deadlines.load(Ordering::SeqCst), deadlines + 1);
    assert_eq!(probe_attempts(&client, &peer.probes, "last").await, 2);

    let stats = channel.retry_stats();
    assert_eq!(stats.calls, held as u64 + 8);
    assert_eq!(stats.committed_ok, 3);
    assert_eq!(stats.committed_err, stats.calls - 3);
    assert_eq!(
        stats.calls + stats.policy_retries,
        peer.starts.load(Ordering::SeqCst) as u64
    );
}

#[tokio::test]
async fn resolver_update_preserves_admission_order_across_overlapping_calls() {
    for order in [
        ReplyOrder::FailureFirst,
        ReplyOrder::CreditFirst,
        ReplyOrder::CreditThenDeadline,
    ] {
        tokio::time::timeout(Duration::from_secs(10), overlap_budget_update(order))
            .await
            .expect("resolver and both callers completed");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolver_update_conserves_retry_budget_for_simultaneous_replies() {
    for order in [ReplyOrder::Together, ReplyOrder::TogetherWithDeadline] {
        tokio::time::timeout(Duration::from_secs(10), overlap_budget_update(order))
            .await
            .expect("resolver and concurrent replies completed");
    }
}

#[tokio::test]
async fn resolver_preserves_balance_and_credits_old_calls_at_the_new_ratio() {
    for (old_capacity, capacity, old_ratio) in [(4, 4, 3), (4, 8, 3), (8, 4, 3), (4, 4, 1)] {
        tokio::time::timeout(
            Duration::from_secs(10),
            check_delayed_settlement(old_capacity, capacity, old_ratio, true),
        )
        .await
        .expect("resolver and peer completed");
    }
}

#[tokio::test]
async fn resolver_debits_old_calls_using_their_original_qualifying_statuses() {
    for (old_capacity, capacity, old_ratio) in [(4, 4, 3), (4, 8, 3), (8, 4, 3), (4, 4, 1)] {
        tokio::time::timeout(
            Duration::from_secs(10),
            check_delayed_settlement(old_capacity, capacity, old_ratio, false),
        )
        .await
        .expect("resolver and peer completed");
    }
}

#[tokio::test]
async fn invalid_updates_keep_last_good_and_valid_updates_apply() {
    let txt = Arc::new(CellTxt {
        current: tokio::sync::Mutex::new(TxtOutcome::Doc(RETRY_DOC.into())),
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&attempts);
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Flaky { attempts: worker })
            .serve_listener(listener)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let a = Arc::new(ScriptA {
        steps: tokio::sync::Mutex::new(vec![vec![addr]]),
    });
    let config = ResolverConfig::with_dns_provider(bounds(), a).with_txt_provider(txt.clone());
    let channel = Channel::connect_uri("dns:///cfg.invalid:443", config)
        .await
        .expect("channel");
    let client = GreeterClient::new(channel.clone());

    // Phase 1: delivered retry policy drives 3 attempts.
    assert!(has_retry(
        &channel.service_config_doc().expect("initial adopted")
    ));
    let before = attempts.load(Ordering::SeqCst);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("flaky fails");
    assert_eq!(attempts.load(Ordering::SeqCst) - before, 3);

    // Phase 2: garbage TXT keeps the last good document.
    *txt.current.lock().await = TxtOutcome::Garbage;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(has_retry(&channel.service_config_doc().expect("kept good")));
    let before = attempts.load(Ordering::SeqCst);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("flaky fails");
    assert_eq!(attempts.load(Ordering::SeqCst) - before, 3);

    // A failed TXT fetch also keeps the last good document.
    *txt.current.lock().await = TxtOutcome::Fail;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(has_retry(&channel.service_config_doc().expect("kept good")));

    // Phase 3: a new valid document applies live: 1 attempt, no retry.
    *txt.current.lock().await = TxtOutcome::Doc(PLAIN_DOC.into());
    wait_for_retry(&channel, false).await;
    let before = attempts.load(Ordering::SeqCst);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("flaky fails");
    assert_eq!(attempts.load(Ordering::SeqCst) - before, 1);

    // Recovery: the retry document returns and retries resume.
    *txt.current.lock().await = TxtOutcome::Doc(RETRY_DOC.into());
    wait_for_retry(&channel, true).await;
    let before = attempts.load(Ordering::SeqCst);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("flaky fails");
    assert_eq!(attempts.load(Ordering::SeqCst) - before, 3);
}

struct Probe(&'static str);

impl LbPolicyFactory for Probe {
    fn name(&self) -> &str {
        self.0
    }
}

#[test]
fn lb_selection_prefers_first_registered() {
    register_lb_policy_factory(Arc::new(Probe("round_robin")));
    register_lb_policy_factory(Arc::new(Probe("test_custom")));
    let config = ServiceConfig::parse(
        r#"{"loadBalancingConfig": [
            {"no_such_policy": {}},
            {"test_custom": {"n": 1}},
            {"round_robin": {}}
        ]}"#,
    )
    .expect("parses");
    let selected = select_lb_policy(&config).expect("selected");
    assert_eq!(selected.name, "test_custom");
}

#[test]
fn load_balancing_config_overrides_the_legacy_name_even_when_invalid() {
    let modern = ServiceConfig::parse(
        r#"{"loadBalancingPolicy":false,"loadBalancingConfig":[{"pick_first":{}}]}"#,
    )
    .expect("modern list wins");
    assert_eq!(
        modern.lb_policies().first().expect("policy").name(),
        "pick_first"
    );
    assert_invalid(r#"{"loadBalancingPolicy":false}"#, &["loadBalancingPolicy"]);
    assert_invalid(
        r#"{"loadBalancingPolicy":"round_robin","loadBalancingConfig":[]}"#,
        &["loadBalancingConfig"],
    );
}

// --- FL-07: approved-contract §13 vectors ------------------------------------
// Numbered per docs/service-config.md §13. "Invalid" always means
// `Code::InvalidArgument` with a message naming the offending entry/field.

/// Assert `doc` fails with `InvalidArgument` naming every `fragments`.
fn assert_invalid(doc: &str, fragments: &[&str]) {
    let err = ServiceConfig::parse(doc).expect_err("document must be invalid");
    assert_eq!(err.code(), Code::InvalidArgument);
    for fragment in fragments {
        assert!(
            err.message().contains(fragment),
            "message {:?} names {fragment:?}",
            err.message()
        );
    }
}

/// `{"methodConfig": [{"name": [{}], "retryPolicy": <policy>}]}`.
fn retry_doc(policy: &str) -> String {
    format!(r#"{{"methodConfig": [{{"name": [{{}}], "retryPolicy": {policy}}}]}}"#)
}

/// Baseline valid policy `f0` from §13.2.
const F0: &str = r#"{"maxAttempts": 3, "initialBackoff": "0.1s", "maxBackoff": "1s", "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}"#;

/// Baseline valid policy with one field replaced by raw JSON `value`.
fn retry_policy_with(field: &str, value: &str) -> String {
    let mut policy = serde_json::from_str::<serde_json::Value>(F0).expect("f0");
    policy[field] = serde_json::from_str(value).expect("value");
    retry_doc(&policy.to_string())
}

/// Baseline valid policy with one field removed.
fn retry_policy_without(field: &str) -> String {
    let mut policy = serde_json::from_str::<serde_json::Value>(F0).expect("f0");
    policy
        .as_object_mut()
        .expect("object")
        .remove(field)
        .expect("field");
    retry_doc(&policy.to_string())
}

/// The global retry policy of a one-entry doc.
fn global_policy(config: &ServiceConfig) -> &RetryPolicy {
    config
        .method_config("", "")
        .expect("global entry")
        .retry_policy
        .as_ref()
        .expect("retry policy")
}

#[test]
fn fl07_vec01_rejects_garbage() {
    assert_invalid("not json", &["not valid JSON"]);
}

#[test]
fn fl07_vec02_requires_object() {
    assert_invalid("[]", &["must be a JSON object"]);
}

#[test]
fn fl07_vec03_method_config_must_be_array() {
    assert_invalid(
        r#"{"methodConfig": {}}"#,
        &["methodConfig", "must be an array"],
    );
}

#[test]
fn fl07_vec04_entry_must_be_object() {
    assert_invalid(
        r#"{"methodConfig": ["x"]}"#,
        &["methodConfig[0]", "must be an object"],
    );
}

#[test]
fn fl07_vec05_name_must_be_array() {
    assert_invalid(
        r#"{"methodConfig": [{"name": {}}]}"#,
        &["methodConfig[0].name", "must be an array"],
    );
}

#[test]
fn fl07_vec06_method_without_service() {
    assert_invalid(
        r#"{"methodConfig": [{"name": [{"method": "M"}]}]}"#,
        &["methodConfig[0].name[0]", "method without service"],
    );
}

#[test]
fn fl07_vec07_duplicates_rejected() {
    // Same exact pair in two entries.
    assert_invalid(
        r#"{"methodConfig": [
            {"name": [{"service": "s", "method": "m"}]},
            {"name": [{"service": "s", "method": "m"}]}
        ]}"#,
        &["duplicate"],
    );
    // Two global defaults.
    assert_invalid(
        r#"{"methodConfig": [{"name": [{}]}, {"name": [{}]}]}"#,
        &["duplicate"],
    );
    // Two missing names are two global defaults.
    assert_invalid(
        r#"{"methodConfig": [{}, {"timeout": "1s"}]}"#,
        &["duplicate"],
    );
    // Same pair twice inside one entry.
    assert_invalid(
        r#"{"methodConfig": [{"name": [{"service": "s"}, {"service": "s"}]}]}"#,
        &["duplicate"],
    );
}

#[test]
fn fl07_vec08_retry_and_hedging_exclusive() {
    let doc = format!(
        r#"{{"methodConfig": [{{"name": [{{}}], "retryPolicy": {F0}, "hedgingPolicy": {{"maxAttempts": 2}}}}]}}"#
    );
    assert_invalid(&doc, &["methodConfig[0]", "retryPolicy", "hedgingPolicy"]);
}

#[test]
fn fl07_vec09_unknown_fields_ignored() {
    let config = ServiceConfig::parse(
        r#"{"methodConfig": [{"name": [{}], "futureField": 1}], "topLevelFuture": {}}"#,
    )
    .expect("unknown fields are ignored");
    let method = config
        .method_config("any.Service", "AnyMethod")
        .expect("global default covers everything");
    assert_eq!(
        method.names,
        vec![MethodName {
            service: String::new(),
            method: String::new(),
        }]
    );
    assert_eq!(method.wait_for_ready, None);
    assert_eq!(method.timeout, None);
    assert_eq!(method.max_request_message_bytes, None);
    assert_eq!(method.max_response_message_bytes, None);
    assert!(method.retry_policy.is_none());
    assert!(method.hedging_policy.is_none());
}

#[test]
fn fl07_vec10_baseline_policy() {
    let config = ServiceConfig::parse(&retry_doc(F0)).expect("f0 is valid");
    let policy = global_policy(&config);
    assert_eq!(policy.max_attempts, 3);
    assert_eq!(policy.initial_backoff, Duration::from_millis(100));
    assert_eq!(policy.max_backoff, Duration::from_secs(1));
    assert_eq!(policy.backoff_multiplier, 2.0);
    assert_eq!(policy.per_attempt_recv_timeout, None);
    assert_eq!(policy.retryable_status_codes.len(), 1);
    assert!(policy.retryable_status_codes.contains(&Code::Unavailable));
}

#[test]
fn fl07_vec11_max_attempts_validated() {
    assert_invalid(
        &retry_policy_without("maxAttempts"),
        &["methodConfig[0].retryPolicy.maxAttempts", "is required"],
    );
    for raw in ["1", "0", "-2", "2.5", "\"3\""] {
        assert_invalid(
            &retry_policy_with("maxAttempts", raw),
            &["methodConfig[0].retryPolicy.maxAttempts"],
        );
    }
}

#[test]
fn fl07_vec12_max_attempts_clamped() {
    let config = ServiceConfig::parse(&retry_policy_with("maxAttempts", "7")).expect("clamps to 5");
    assert_eq!(global_policy(&config).max_attempts, 5);
}

/// Malformed durations from vectors 13/14/18: suffix-less, negative,
/// over-precise, non-numeric, non-string, empty.
const BAD_DURATIONS: [&str; 6] = [
    "\"100ms\"",
    "\"-1s\"",
    "\"1.1234567899s\"",
    "\"abc\"",
    "0.1",
    "\"\"",
];

#[test]
fn fl07_vec13_initial_backoff_validated() {
    assert_invalid(
        &retry_policy_without("initialBackoff"),
        &["methodConfig[0].retryPolicy.initialBackoff", "is required"],
    );
    for raw in BAD_DURATIONS {
        assert_invalid(
            &retry_policy_with("initialBackoff", raw),
            &["methodConfig[0].retryPolicy.initialBackoff"],
        );
    }
    // "0s" is valid (§5): zero backoff is the operator's choice.
    let config = ServiceConfig::parse(&retry_policy_with("initialBackoff", "\"0s\""))
        .expect("zero backoff is valid");
    assert_eq!(global_policy(&config).initial_backoff, Duration::ZERO);
}

#[test]
fn fl07_vec14_max_backoff_validated() {
    assert_invalid(
        &retry_policy_without("maxBackoff"),
        &["methodConfig[0].retryPolicy.maxBackoff", "is required"],
    );
    for raw in BAD_DURATIONS {
        assert_invalid(
            &retry_policy_with("maxBackoff", raw),
            &["methodConfig[0].retryPolicy.maxBackoff"],
        );
    }
}

#[test]
fn fl07_vec15_multiplier_validated() {
    assert_invalid(
        &retry_policy_without("backoffMultiplier"),
        &[
            "methodConfig[0].retryPolicy.backoffMultiplier",
            "is required",
        ],
    );
    for raw in ["0", "-1.5", "\"2\""] {
        assert_invalid(
            &retry_policy_with("backoffMultiplier", raw),
            &["methodConfig[0].retryPolicy.backoffMultiplier"],
        );
    }
    // JSON has no NaN/Infinity literals; they arrive via parse_value overlays
    // (serde_json cannot even represent them: they decode as null).
    for raw in [f64::NAN, f64::INFINITY] {
        let mut value = serde_json::from_str::<serde_json::Value>(&retry_doc(F0)).expect("doc");
        value["methodConfig"][0]["retryPolicy"]["backoffMultiplier"] = serde_json::Value::from(raw);
        let err = ServiceConfig::parse_value(&value).expect_err("non-finite rejected");
        assert_eq!(err.code(), Code::InvalidArgument);
        assert!(
            err.message()
                .contains("methodConfig[0].retryPolicy.backoffMultiplier"),
            "message {:?} names the field",
            err.message()
        );
    }
}

#[test]
fn fl07_vec16_codes_shape_validated() {
    assert_invalid(
        &retry_policy_without("retryableStatusCodes"),
        &[
            "methodConfig[0].retryPolicy.retryableStatusCodes",
            "is required",
        ],
    );
    assert_invalid(
        &retry_policy_with("retryableStatusCodes", "[]"),
        &["retryableStatusCodes", "must not be empty"],
    );
    assert_invalid(
        &retry_policy_with("retryableStatusCodes", "\"UNAVAILABLE\""),
        &["retryableStatusCodes", "must be an array"],
    );
}

#[test]
fn fl07_vec17_code_names_validated() {
    // Unknown names are validation errors, not skips.
    assert_invalid(
        &retry_policy_with("retryableStatusCodes", r#"["UNAVAILABLE", "BOGUS"]"#),
        &[
            "methodConfig[0].retryPolicy.retryableStatusCodes[1]",
            "BOGUS",
        ],
    );
    // Numeric spellings follow Code::from_str.
    let config = ServiceConfig::parse(&retry_policy_with("retryableStatusCodes", r#"["14"]"#))
        .expect("numeric UNAVAILABLE");
    let codes = &global_policy(&config).retryable_status_codes;
    assert_eq!(codes.len(), 1);
    assert!(codes.contains(&Code::Unavailable));
    for raw in [r#"["17"]"#, r#"["-1"]"#] {
        assert_invalid(
            &retry_policy_with("retryableStatusCodes", raw),
            &["retryableStatusCodes"],
        );
    }
}

#[test]
fn service_config_status_codes_validate_each_array_member() {
    for (policy, field) in [
        ("retryPolicy", "retryableStatusCodes"),
        ("hedgingPolicy", "nonFatalStatusCodes"),
    ] {
        let doc = |values: serde_json::Value| {
            let mut entry = serde_json::json!({"maxAttempts":2, "hedgingDelay":"0s",
                "initialBackoff":"1s", "maxBackoff":"1s", "backoffMultiplier":1});
            entry[field] = values;
            serde_json::json!({"methodConfig":[{"name":[{}], (policy):entry}]}).to_string()
        };
        let config = ServiceConfig::parse(&doc(serde_json::json!([
            0,
            2,
            "PeRmIsSiOn_DeNiEd",
            14,
            "14",
            "unavailable",
            16
        ])))
        .expect("integer codes and case-insensitive names");
        let method = config
            .method_config("svc", "Method")
            .expect("default policy");
        let expected = [
            Code::Ok,
            Code::Unknown,
            Code::PermissionDenied,
            Code::Unavailable,
            Code::Unauthenticated,
        ];
        let codes = if let Some(retry) = &method.retry_policy {
            &retry.retryable_status_codes
        } else {
            &method
                .hedging_policy
                .as_ref()
                .unwrap()
                .non_fatal_status_codes
        };
        assert!(codes.iter().copied().eq(expected));

        for invalid in [
            serde_json::json!(-1),
            serde_json::json!(17),
            serde_json::json!(4294967298_u64),
            serde_json::json!(14.5),
            serde_json::json!(true),
            serde_json::json!(null),
            serde_json::json!(["UNAVAILABLE"]),
            serde_json::json!({}),
            serde_json::json!(" Unavailable "),
        ] {
            let error = ServiceConfig::parse(&doc(serde_json::json!([2, invalid])))
                .expect_err("invalid member");
            assert_eq!(error.code(), Code::InvalidArgument);
            assert!(
                error
                    .message()
                    .contains(&format!("methodConfig[0].{policy}.{field}[1]"))
            );
        }
    }
}

#[test]
fn fl07_vec18_per_attempt_timeout() {
    let config = ServiceConfig::parse(&retry_policy_with("perAttemptRecvTimeout", "\"0.5s\""))
        .expect("valid per-attempt timeout");
    assert_eq!(
        global_policy(&config).per_attempt_recv_timeout,
        Some(Duration::from_millis(500))
    );
    for raw in ["\"500ms\"", "\"-2s\""] {
        assert_invalid(
            &retry_policy_with("perAttemptRecvTimeout", raw),
            &["methodConfig[0].retryPolicy.perAttemptRecvTimeout"],
        );
    }
    // Absent stays None.
    let config = ServiceConfig::parse(&retry_doc(F0)).expect("f0");
    assert_eq!(global_policy(&config).per_attempt_recv_timeout, None);
}

#[test]
fn fl07_vec19_throttling_valid() {
    let config =
        ServiceConfig::parse(r#"{"retryThrottling": {"maxTokens": 10, "tokenRatio": 0.5}}"#)
            .expect("valid throttling");
    let throttle = config.retry_throttling().expect("throttling");
    assert_eq!(throttle.max_tokens, 10.0);
    assert_eq!(throttle.token_ratio, 0.5);
}

#[test]
fn fl07_vec20_throttling_validated() {
    for doc in [
        r#"{"retryThrottling": []}"#,
        r#"{"retryThrottling": {"tokenRatio": 0.5}}"#,
        r#"{"retryThrottling": {"maxTokens": 10}}"#,
        r#"{"retryThrottling": {"maxTokens": 0, "tokenRatio": 0.5}}"#,
        r#"{"retryThrottling": {"maxTokens": 10, "tokenRatio": -1}}"#,
        r#"{"retryThrottling": {"maxTokens": "lots", "tokenRatio": 0.5}}"#,
    ] {
        assert_invalid(doc, &["retryThrottling"]);
    }
    // Non-finite via a parse_value overlay.
    let mut value = serde_json::from_str::<serde_json::Value>(
        r#"{"retryThrottling": {"maxTokens": 10, "tokenRatio": 0.5}}"#,
    )
    .expect("doc");
    value["retryThrottling"]["tokenRatio"] = serde_json::Value::from(f64::INFINITY);
    let err = ServiceConfig::parse_value(&value).expect_err("non-finite rejected");
    assert_eq!(err.code(), Code::InvalidArgument);
    assert!(
        err.message().contains("retryThrottling.tokenRatio"),
        "message {:?} names the field",
        err.message()
    );
}

#[tokio::test]
async fn retry_throttling_capacity_is_bounded() {
    let channel = Channel::connect_lazy("127.0.0.1:1").expect("lazy channel");
    for (capacity, expected) in [("999.5", 999.5), ("1000", 1000.0), ("1e3", 1000.0)] {
        let doc = format!(
            r#"{{"methodConfig": [], "retryThrottling": {{"maxTokens": {capacity}, "tokenRatio": 0.5466}}}}"#
        );
        let attached = channel
            .clone()
            .service_config(&doc)
            .expect("valid capacity");
        let config = attached.service_config_doc().expect("attached document");
        let throttle = config.retry_throttling().expect("throttling");
        assert_eq!(throttle.max_tokens, expected);
        assert_eq!(throttle.token_ratio, 0.5466);
    }

    for doc in [
        r#"{"retryThrottling":{"maxTokens":1000.001,"tokenRatio":0.5}}"#,
        r#"{"methodConfig":[],"retryThrottling":{"maxTokens":1001,"tokenRatio":0.5}}"#,
        r#"{"retryThrottling":{"maxTokens":18014398509481984,"tokenRatio":0.5}}"#,
    ] {
        assert_invalid(doc, &["retryThrottling.maxTokens", "1000"]);
        let err = channel
            .clone()
            .service_config(doc)
            .expect_err("oversized capacity");
        assert_eq!(err.code(), Code::InvalidArgument);
    }
}

#[test]
fn fl07_vec21_unknown_lb_policy_skips() {
    let doc = format!(
        r#"{{"loadBalancingConfig": [{{"no_such_policy": {{"n": 1}}}}], "methodConfig": [{{"name": [{{}}], "retryPolicy": {F0}}}]}}"#
    );
    let config = ServiceConfig::parse(&doc).expect("unknown LB never invalidates retry parse");
    assert_eq!(config.lb_policies().len(), 1);
    assert!(matches!(
        config.lb_policies()[0],
        LbPolicyConfig::Unknown(_)
    ));
    assert_eq!(global_policy(&config).max_attempts, 3);
}

#[test]
fn fl07_vec22_precedence_by_specificity() {
    let exact = r#"{"name": [{"service": "s", "method": "m"}], "timeout": "2s"}"#;
    let service = r#"{"name": [{"service": "s"}], "timeout": "1s"}"#;
    let global = r#"{"name": [{}], "timeout": "3s"}"#;
    // Specificity wins in every document order.
    for order in [
        [exact, service, global],
        [exact, global, service],
        [service, exact, global],
        [service, global, exact],
        [global, exact, service],
        [global, service, exact],
    ] {
        let doc = format!(
            r#"{{"methodConfig": [{}, {}, {}]}}"#,
            order[0], order[1], order[2]
        );
        let config = ServiceConfig::parse(&doc).expect("precedence doc parses");
        let timeout = |s: &str, m: &str| config.method_config(s, m).expect("covered").timeout;
        assert_eq!(timeout("s", "m"), Some(Duration::from_secs(2)));
        assert_eq!(timeout("s", "other"), Some(Duration::from_secs(1)));
        assert_eq!(timeout("t", "u"), Some(Duration::from_secs(3)));
    }
    // Absent global: uncovered calls resolve to None.
    let config = ServiceConfig::parse(&format!(r#"{{"methodConfig": [{exact}, {service}]}}"#))
        .expect("parses");
    assert!(config.method_config("t", "u").is_none());
}

#[test]
fn fl07_vec23_empty_doc_resolves_nothing() {
    for doc in ["{}", PLAIN_DOC] {
        let config = ServiceConfig::parse(doc).expect("empty doc parses");
        assert!(config.is_empty());
        assert!(config.lb_policies().is_empty());
        assert!(config.retry_throttling().is_none());
        assert!(config.method_config("s", "m").is_none());
    }
}

#[tokio::test]
async fn fl07_vec23_channel_without_config_has_no_policy() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let worker = Arc::clone(&attempts);
    let (addr, _guard) = common::serve(Flaky { attempts: worker }, ServerConfig::new())
        .await
        .expect("serve");
    let channel = Channel::connect(addr).await.expect("connect");
    assert!(channel.service_config_doc().is_none());
    let client = GreeterClient::new(channel);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("flaky fails");
    // No policy, no policy retry: exactly one execution.
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
}

#[test]
fn lb_selection_skips_unregistered_and_typed() {
    let unregistered = ServiceConfig::parse(
        r#"{"loadBalancingConfig": [{"service_config_selection_no_factory": {}}]}"#,
    )
    .expect("parses");
    assert!(select_lb_policy(&unregistered).is_none());

    // Other tests can build channels and register built-ins concurrently.
    // Initialize them explicitly instead of comparing two registry snapshots.
    pbrs_grpc::lb::ensure_default_policies_registered();
    let config = ServiceConfig::parse(
        r#"{"loadBalancingConfig": [
            {"service_config_selection_no_factory": {}},
            {"pick_first": {"shuffleAddressList": true}}
        ]}"#,
    )
    .expect("parses");
    let selected = select_lb_policy(&config).expect("registered policy selected");
    assert_eq!(selected.name, "pick_first");
    assert!(matches!(
        selected.policy,
        LbPolicyConfig::PickFirst {
            shuffle_address_list: true
        }
    ));
    assert!(select_lb_policy(&unregistered).is_none());
    let bare = ServiceConfig::parse(r#"{"methodConfig": []}"#).expect("parses");
    assert!(select_lb_policy(&bare).is_none());
}
