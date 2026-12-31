mod orca;

use super::resolved::ResolverPicker;
use super::{Channel, ConnSlot, reconcile_rr};
use crate::resolver::Resolution;
use crate::resolver::ResolvedAddress;
use crate::status::Code;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
struct BackoffPeer {
    calls: Arc<std::sync::atomic::AtomicUsize>,
    retry_entered: Arc<tokio::sync::Notify>,
    release_retry: Arc<tokio::sync::Notify>,
}

impl BackoffPeer {
    async fn execute(
        &self,
        request: &crate::Request<crate::HelloRequest>,
    ) -> Result<(), crate::Status> {
        let execution = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if execution == 0 {
            return Err(crate::Status::unavailable("eligible rejection"));
        }
        if request.get_ref().name() == "retrying" {
            self.retry_entered.notify_one();
            self.release_retry.notified().await;
        }
        Ok(())
    }
}

impl crate::Greeter for BackoffPeer {
    async fn say_hello(
        &self,
        request: crate::Request<crate::HelloRequest>,
    ) -> Result<crate::Response<crate::HelloReply>, crate::Status> {
        self.execute(&request).await?;
        Ok(crate::Response::new(crate::HelloReply::new()))
    }

    async fn server_hello(
        &self,
        request: crate::Request<crate::HelloRequest>,
    ) -> Result<crate::Response<crate::Streaming<crate::HelloReply>>, crate::Status> {
        self.execute(&request).await?;
        let (tx, stream) = crate::Streaming::channel(1);
        drop(tx);
        Ok(crate::Response::new(stream))
    }
}

struct BackoffObserver(Arc<tokio::sync::Notify>);

impl crate::LifecycleObserver for BackoffObserver {
    fn on_attempt_end(&self, _: &crate::AttemptLabels<'_>, status: &crate::Status, _: Duration) {
        if status.code() == Code::Unavailable {
            self.0.notify_one();
        }
    }
}

struct BackoffDns(std::net::SocketAddr);

impl crate::resolver::DnsLookup for BackoffDns {
    fn lookup(
        &self,
        _: &str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Vec<std::net::SocketAddr>, std::io::Error>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async { Ok(vec![self.0]) })
    }
}

struct BackoffTxt(&'static str);

impl crate::resolver::TxtLookup for BackoffTxt {
    fn fetch_txt(
        &self,
        _: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<String>, std::io::Error>> + Send + '_>,
    > {
        Box::pin(async { Ok(vec![self.0.to_owned()]) })
    }
}

struct AbortBackoffPeer(tokio::task::JoinHandle<()>);

impl Drop for AbortBackoffPeer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn attempt_loads(channel: &Channel) -> (usize, usize, u64) {
    let pool = channel
        .inner
        .loads
        .iter()
        .map(|load| load.snapshot().0)
        .sum();
    let mut busy = 0;
    let active = match &channel.inner.endpoint {
        super::Endpoint::Resolved { picker, .. } => picker.borrow().clone(),
        _ => None,
    };
    if let Some(picker) = &active {
        let table = &picker.table;
        for slot in table.conns.lock().await.values() {
            busy += slot
                .lock()
                .await
                .busy
                .as_ref()
                .map_or(0, |busy| busy.count());
        }
    } else {
        for slot in &channel.inner.slots {
            busy += slot
                .lock()
                .await
                .busy
                .as_ref()
                .map_or(0, |busy| busy.count());
        }
    }
    let least_request = if let Some(picker) = &active {
        let crate::lb::LbPolicy::LeastRequest(policy) = &picker.policy else {
            panic!("expected least_request")
        };
        policy
            .loads_snapshot()
            .await
            .iter()
            .map(|(_, load)| load)
            .sum()
    } else {
        0
    };
    (pool, busy, least_request)
}

async fn test_channel(
    addr: std::net::SocketAddr,
    config: crate::ChannelConfig,
    policy: &'static str,
    resolved: bool,
    scheme: &str,
) -> Channel {
    if resolved {
        let bounds = crate::resolver::DnsConfig::new(
            Duration::from_millis(50),
            Duration::from_secs(1),
            Duration::from_millis(100),
            Duration::from_millis(50),
            Duration::from_millis(200),
            Duration::from_secs(1),
        )
        .expect("DNS bounds");
        let resolver =
            crate::resolver::ResolverConfig::with_dns_provider(bounds, Arc::new(BackoffDns(addr)))
                .with_txt_provider(Arc::new(BackoffTxt(policy)));
        Channel::connect_uri_with(&format!("dns:///{scheme}.invalid:443"), config, resolver)
            .await
            .unwrap_or_else(|status| panic!("resolved channel: {status}"))
    } else {
        Channel::connect_with(addr, config)
            .await
            .expect("channel")
            .service_config(policy)
            .expect("policy")
    }
}

#[derive(Default, Clone)]
struct StreamPeer(Arc<tokio::sync::Notify>);

impl crate::Greeter for StreamPeer {
    async fn client_hello(
        &self,
        request: crate::Request<crate::Streaming<crate::HelloRequest>>,
    ) -> Result<crate::Response<crate::HelloReply>, crate::Status> {
        let mut input = request.into_inner();
        self.0.notify_one();
        while input.message().await?.is_some() {}
        Ok(crate::Response::new(crate::HelloReply::new()))
    }

    async fn stream_hello(
        &self,
        request: crate::Request<crate::Streaming<crate::HelloRequest>>,
    ) -> Result<crate::Response<crate::Streaming<crate::HelloReply>>, crate::Status> {
        let mut input = request.into_inner();
        let (tx, stream) = crate::Streaming::channel(1);
        drop(tokio::spawn(async move {
            while let Ok(Some(_)) = input.message().await {
                if tx.send(crate::HelloReply::new()).await.is_err() {
                    break;
                }
            }
        }));
        Ok(crate::Response::new(stream))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_waiting_for_the_table_does_not_reinsert_a_removed_address() {
    let channel = test_channel(
        "127.0.0.1:1".parse().expect("test address"),
        crate::ChannelConfig::new(),
        r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
        true,
        "removed",
    )
    .await;
    let super::Endpoint::Resolved { picker, .. } = &channel.inner.endpoint else {
        panic!("resolver")
    };
    let picker = picker.borrow().clone().expect("picker");
    let entries = picker.table.conns.lock().await;
    let started = Arc::new(std::sync::Barrier::new(2));
    let pending = tokio::spawn({
        let (inner, started) = (Arc::clone(&channel.inner), Arc::clone(&started));
        async move {
            started.wait();
            inner.acquire(false, None, None, None).await.map(|_| ())
        }
    });
    started.wait();
    // Let the other thread reach the table lock. It has no signal for that.
    tokio::time::sleep(Duration::from_millis(50)).await;
    // Model the resolver publishing its empty snapshot while it
    // owns the table and before the waiting acquisition can resume.
    picker.policy.update(Vec::new()).await;
    drop(entries);
    assert!(pending.await.expect("join").is_err());
    assert!(picker.table.conns.lock().await.is_empty());
}

fn preface(socket: tokio::net::TcpStream) -> AbortBackoffPeer {
    AbortBackoffPeer(tokio::spawn(async move {
        if let Ok(mut conn) = ::h2::server::handshake(socket).await {
            drop(conn.accept().await);
        }
    }))
}

#[tokio::test(start_paused = true)]
async fn an_idle_dial_group_bounds_work_and_wakes_waiters_on_release_or_install() {
    use crate::client::call::poll_now;
    let slot = super::empty_slot();
    let dials = super::Dials::current(&mut *slot.lock().await, 0).expect("current");
    let attempts = std::sync::atomic::AtomicUsize::new(0);
    let limit = Duration::from_secs(2);
    let start = || {
        Box::pin(dials.run(limit, async {
            attempts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::future::pending::<Result<(), crate::Status>>().await
        }))
    };
    let mut first = start();
    let mut second = start();
    let mut queued = start();
    assert!(poll_now(first.as_mut()).is_none());
    assert!(poll_now(second.as_mut()).is_none());
    assert!(poll_now(queued.as_mut()).is_none());
    assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 2);
    drop(first);
    assert!(poll_now(queued.as_mut()).is_none());
    assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 3);
    // Two parked attempts cannot indefinitely block an RPC with no deadline.
    let (result, _) = start().await.expect("generation still open");
    assert_eq!(
        result.expect_err("deadline").code(),
        crate::Code::Unavailable
    );
    let mut waiting = start();
    assert!(poll_now(waiting.as_mut()).is_none());
    slot.lock().await.advance();
    assert!(second.await.is_none());
    assert!(queued.await.is_none());
    assert!(waiting.await.is_none());
    assert!(start().await.is_none());
    assert!(super::Dials::current(&mut *slot.lock().await, 0).is_none());
    assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 3);
}

/// Accept connections and complete their HTTP/2 handshakes.
fn accept_all(listener: tokio::net::TcpListener) -> AbortBackoffPeer {
    AbortBackoffPeer(tokio::spawn(async move {
        let mut peers = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            peers.push(preface(socket));
        }
    }))
}

/// Poll `call` at most `polls` times and let it take one tokio resource per
/// poll, so that successive counts stop it at every point where it can wait.
/// Returns whether it finished.
async fn stop_after<F: Future + Unpin>(call: &mut F, polls: usize) -> bool {
    use std::task::Poll;
    let mut done = 0;
    // The caller may have used part of this turn's budget.
    tokio::task::yield_now().await;
    std::future::poll_fn(|cx| {
        if done == polls {
            return Poll::Ready(false);
        }
        done += 1;
        // Tokio gives a task 128 units each time it runs.
        for _ in 0..127 {
            let unit = std::pin::pin!(tokio::task::consume_budget());
            assert!(unit.poll(cx).is_ready(), "a fresh budget");
        }
        Pin::new(&mut *call).poll(cx).map(|_| true)
    })
    .await
}

/// One endpoint: an address that refuses connections, then one that works.
struct Alternates(std::net::SocketAddr, std::net::SocketAddr, &'static str);

impl crate::resolver::ResolverFactory for Alternates {
    fn scheme(&self) -> &str {
        "alternates"
    }

    fn build(
        &self,
        _: &crate::resolver::ParsedTarget,
        _: &crate::resolver::ResolverConfig,
    ) -> Pin<
        Box<dyn Future<Output = Result<crate::resolver::BuiltResolver, crate::Status>> + Send + '_>,
    > {
        let endpoint = crate::resolver::ResolvedEndpoint::new(ResolvedAddress::Tcp(self.0))
            .with_alternate(ResolvedAddress::Tcp(self.1));
        let resolution = Resolution::from_endpoints(vec![endpoint], 0)
            .with_service_config(Some(self.2.to_owned()));
        Box::pin(async move {
            Ok(crate::resolver::BuiltResolver::spawn(
                resolution,
                |_updates| std::future::pending(),
            ))
        })
    }
}

/// A call that its caller stops polling must not keep a lock that later
/// calls need, wherever it stops.
#[tokio::test]
async fn a_call_parked_at_any_point_does_not_block_the_next_call() {
    for mode in [
        "direct",
        "balanced",
        "sticky",
        "round_robin",
        "least_request",
        "outlier",
        "alternates",
        "sticky_alternates",
    ] {
        for warm in [false, true] {
            let mut stops = 0;
            loop {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind");
                let addr = listener.local_addr().expect("address");
                let _peer = accept_all(listener);
                let config = crate::ChannelConfig::new();
                let policy = match mode {
                    "round_robin" => r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
                    "least_request" => {
                        r#"{"loadBalancingConfig":[{"least_request_experimental":{}}]}"#
                    }
                    "outlier" => {
                        r#"{"loadBalancingConfig":[{"outlier_detection":{"childPolicy":[{"round_robin":{}}]}}]}"#
                    }
                    _ => "{}",
                };
                let channel = match mode {
                    "direct" => Channel::connect_lazy(addr).expect("lazy"),
                    "balanced" => {
                        let endpoint = crate::Endpoint::from_shared(format!("http://{addr}/park"))
                            .expect("endpoint");
                        crate::Endpoint::balance_list([endpoint], config)
                            .await
                            .expect("balanced")
                    }
                    "alternates" | "sticky_alternates" => {
                        let policy = match mode {
                            "alternates" => r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
                            _ => "{}",
                        };
                        let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
                        let dead = closed.local_addr().expect("address");
                        drop(closed);
                        let resolver = Arc::new(Alternates(dead, addr, policy));
                        let config = crate::resolver::ResolverConfig::static_only();
                        Channel::connect_uri("alternates:x", config.with_resolver(resolver))
                            .await
                            .expect("alternates")
                    }
                    _ => test_channel(addr, config, policy, true, mode).await,
                };
                let acquire = || Box::pin(channel.inner.acquire(true, None, None, None));
                if warm {
                    acquire().await.expect("warm connection");
                }
                let mut parked = acquire();
                let finished = stop_after(&mut parked, stops).await;
                tokio::time::timeout(Duration::from_secs(3), acquire())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("{mode}, warm {warm}: blocked by a call stopped after {stops} polls")
                    })
                    .expect("next call");
                if finished {
                    break;
                }
                parked.await.expect("the parked call resumes");
                stops += 1;
                assert!(stops < 200, "{mode} never finished");
            }
        }
    }
}

/// A caller can stop polling its call and keep it, as `select!` does. Two
/// such calls whose handshakes are ready must not block every later one.
#[tokio::test]
async fn calls_parked_with_a_finished_handshake_do_not_block_the_next_call() {
    tokio::time::timeout(Duration::from_secs(20), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("address");
        let channel = Channel::connect_lazy(addr).expect("lazy");
        let acquire = || Box::pin(channel.inner.acquire(true, None, None, None));
        let mut parked = [acquire(), acquire()];
        let mut peers = Vec::new();
        for call in &mut parked {
            tokio::select! {
                peer = listener.accept() => peers.push(preface(peer.expect("parked TCP").0)),
                _ = call => panic!("handshake finished without SETTINGS"),
            }
        }
        let next = acquire();
        let serve = async {
            peers.push(preface(listener.accept().await.expect("next TCP").0));
            std::future::pending::<()>().await;
        };
        let next = tokio::select! {
            next = tokio::time::timeout(Duration::from_secs(5), next) => next,
            () = serve => unreachable!(),
        };
        let next = next
            .expect("parked calls blocked the next one")
            .expect("connection");
        let driver = next.driver.expect("driver");
        // The parked calls resume on the connection the new one installed.
        for call in parked {
            let resumed = call.await.expect("resumed").driver.expect("driver");
            assert!(resumed.same_channel(&driver));
        }
    })
    .await
    .expect("bounded test");
}

#[tokio::test]
async fn a_concurrent_dial_reuses_the_winner_before_its_silent_peer_times_out() {
    tokio::time::timeout(Duration::from_secs(10), async {
        for mode in ["direct", "balanced", "sticky", "per-address"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("address");
            let config = crate::ChannelConfig::new();
            let channel = match mode {
                "direct" => Channel::connect_lazy(addr).expect("lazy"),
                "balanced" => {
                    let endpoint = crate::Endpoint::from_shared(format!("http://{addr}/race"))
                        .expect("endpoint");
                    crate::Endpoint::balance_list([endpoint], config)
                        .await
                        .expect("balanced")
                }
                "sticky" => test_channel(addr, config, "{}", true, "sticky").await,
                _ => {
                    test_channel(
                        addr,
                        config,
                        r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
                        true,
                        "concurrent",
                    )
                    .await
                }
            };
            let acquire = || channel.inner.acquire(false, None, None, None);
            let mut slow = std::pin::pin!(acquire());
            let (old, _) = tokio::select! {
                peer = listener.accept() => peer.expect("slow TCP"),
                _ = &mut slow => panic!("slow handshake did not wait for SETTINGS"),
            };
            let mut fast = std::pin::pin!(acquire());
            let (current, _) = tokio::select! {
                peer = listener.accept() => peer.expect("fast TCP"),
                _ = &mut fast => panic!("concurrent handshake did not wait for SETTINGS"),
            };
            let mut queued = std::pin::pin!(acquire());
            assert!(crate::client::call::poll_now(queued.as_mut()).is_none());
            let _peer = preface(current);
            let winner = fast.await.expect("winner");
            let (reused, third) = tokio::join!(&mut slow, &mut queued);
            drop(old);
            let reused =
                reused.unwrap_or_else(|status| panic!("{mode} discarded its winner: {status}"));
            assert!(
                third
                    .expect("queued")
                    .driver
                    .expect("driver")
                    .same_channel(reused.driver.as_ref().expect("reused driver"))
            );
            assert!(
                winner
                    .driver
                    .expect("driver")
                    .same_channel(&reused.driver.expect("reused driver"))
            );
        }
    })
    .await
    .expect("bounded concurrent dials");
}

#[tokio::test]
async fn delayed_dials_cannot_replace_or_back_off_a_returning_address() {
    let grace = Duration::from_secs(30);
    let configs = [
        r#"{"loadBalancingConfig":[{"pick_first":{}}]}"#,
        r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
    ];
    tokio::time::timeout(Duration::from_secs(10), async {
        for config in configs {
            for succeeds in [false, true] {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind");
                let addr = listener.local_addr().expect("address");
                let channel =
                    test_channel(addr, crate::ChannelConfig::new(), config, true, "race").await;
                let super::Endpoint::Resolved { picker, .. } = &channel.inner.endpoint else {
                    panic!("resolver")
                };
                let picker = picker.borrow().clone().expect("picker");
                let mut pending = std::pin::pin!(channel.inner.acquire(false, None, None, None));
                // Hold the first HTTP/2 SETTINGS across removal and re-add.
                let (old, _) = tokio::select! {
                    peer = listener.accept() => peer.expect("first handshake"),
                    _ = &mut pending => panic!("dial needs SETTINGS"),
                };
                picker.refresh(&Resolution::empty(0), grace).await;
                picker
                    .refresh(&Resolution::new(vec![ResolvedAddress::Tcp(addr)], 0), grace)
                    .await;
                let _retired = succeeds.then(|| preface(old));
                let (current, _) = tokio::select! {
                    peer = listener.accept() => peer.expect("redial"),
                    _ = &mut pending => panic!("used stale dial result for {config}"),
                };
                let _live = preface(current);
                let conn = pending.await.expect("new membership");
                let mut stop = conn.driver.as_ref().expect("driver").subscribe();

                // An empty answer drains even a sticky connection. The
                // outstanding lease keeps it alive through the handoff.
                picker.refresh(&Resolution::empty(0), grace).await;
                assert!(!picker.connected());
                assert!(!*stop.borrow());
                drop(conn);
                stop.changed().await.expect("drain");
                assert!(*stop.borrow());
            }
        }
    })
    .await
    .expect("bounded dial and drain");
}

#[tokio::test]
async fn stale_discard_cannot_close_a_readded_address() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let _server = AbortBackoffPeer(tokio::spawn(async move {
        crate::GreeterServer::new(StreamPeer::default())
            .serve_listener(listener)
            .await
            .expect("serve");
    }));
    let config = r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#;
    let channel = test_channel(addr, crate::ChannelConfig::new(), config, true, "discard").await;
    let super::Endpoint::Resolved { picker, .. } = &channel.inner.endpoint else {
        panic!("resolver")
    };
    let picker = picker.borrow().clone().expect("picker");
    let acquire = || channel.inner.acquire(false, None, None, None);
    let old = acquire().await.expect("original");
    picker
        .refresh(&Resolution::empty(0), Duration::from_secs(5))
        .await;
    picker
        .refresh(
            &Resolution::new(vec![ResolvedAddress::Tcp(addr)], 0),
            Duration::from_secs(5),
        )
        .await;
    let current = acquire().await.expect("reconnected");
    use super::ConnectionRoute::Resolved;
    assert!(matches!(
        (&old.route, &current.route),
        (Resolved { entry: a, generation: x }, Resolved { entry: b, generation: y })
            if x == y && !a.ptr_eq(b)
    ));
    let driver = current.driver.as_ref().expect("current driver");
    assert!(!driver.same_channel(old.driver.as_ref().expect("original driver")));

    channel.inner.discard_conn(&old.route).await;
    let reused = acquire().await.expect("reuse");
    assert!(driver.same_channel(reused.driver.as_ref().expect("reused driver")));
    channel.inner.discard_conn(&current.route).await;
    let next = acquire().await.expect("redial");
    assert!(!driver.same_channel(next.driver.as_ref().expect("new driver")));
}

#[tokio::test]
async fn streaming_load_follows_the_attempt_through_terminal_status_and_drop() {
    use crate::{ChannelConfig, HelloReply, HelloRequest, Request};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let peer = StreamPeer::default();
    let entered = peer.0.clone();
    let _server = AbortBackoffPeer(tokio::spawn(async move {
        crate::GreeterServer::new(peer)
            .serve_listener(listener)
            .await
            .expect("serve");
    }));
    let least = r#"{"loadBalancingConfig":[{"least_request":{"choiceCount":2}}]}"#;
    let retry = r#"{"loadBalancingConfig":[{"least_request":{"choiceCount":2}}],
            "methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":2,
            "initialBackoff":"1s","maxBackoff":"1s","backoffMultiplier":1,
            "retryableStatusCodes":["UNAVAILABLE"]}}]}"#;
    tokio::time::timeout(Duration::from_secs(10), async {
        for (resolved, policy) in [(false, least), (true, least), (true, retry)] {
            let config = ChannelConfig::new()
                .connections(if resolved { 1 } else { 2 })
                .max_connection_idle(Duration::from_secs(30));
            let channel = test_channel(addr, config, policy, resolved, "streams").await;
            let active = if resolved { (0, 1, 1) } else { (1, 1, 0) };
            let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(
                "/helloworld.Greeter/ClientHello",
                Request::new(()),
            );
            let task = tokio::spawn(call);
            tx.send(HelloRequest::new()).await.expect("client input");
            entered.notified().await;
            assert_eq!(attempt_loads(&channel).await, active);
            drop(tx);
            let _reply = task.await.expect("call").expect("server reply");
            assert_eq!(attempt_loads(&channel).await, (0, 0, 0));

            for end in ["trailers", "cancel", "drop"] {
                let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(
                    "/helloworld.Greeter/StreamHello",
                    Request::new(()),
                );
                let handle = call.handle();
                tx.send(HelloRequest::new()).await.expect("bidi input");
                let mut stream = call.await.expect("headers").into_inner();
                assert!(stream.message().await.expect("reply").is_some());
                assert_eq!(attempt_loads(&channel).await, active);
                if !resolved {
                    let pick = || channel.inner.pick().expect("pool slot");
                    assert_eq!(pick(), pick(), "new calls prefer the idle connection");
                }
                match end {
                    "trailers" => {
                        drop(tx);
                        stream.trailers().await.expect("trailers");
                        assert!(stream.message().await.expect("EOF").is_none());
                    }
                    "cancel" => {
                        handle.cancel();
                        assert_eq!(
                            stream.message().await.expect_err("cancel").code(),
                            Code::Cancelled
                        );
                    }
                    _ => drop(stream),
                }
                // Terminal status releases routing load immediately. The
                // idle-close lease still belongs to the response object.
                let lease = usize::from(end != "drop");
                assert_eq!(attempt_loads(&channel).await, (0, lease, 0), "{end}");
            }
        }
    })
    .await
    .expect("all streaming calls finish");
}

async fn qualify_backoff_load(server_stream: bool, resolved: bool, scheme: &'static str) {
    use std::sync::atomic::Ordering;
    for exit in ["cancel", "deadline", "retry"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("address");
        let peer = BackoffPeer {
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            retry_entered: Arc::new(tokio::sync::Notify::new()),
            release_retry: Arc::new(tokio::sync::Notify::new()),
        };
        let service = peer.clone();
        let _server = AbortBackoffPeer(tokio::spawn(async move {
            crate::GreeterServer::new(service)
                .serve_listener(listener)
                .await
                .expect("serve");
        }));
        let config = crate::ChannelConfig::new()
            .connections(1)
            .max_concurrent_rpcs(1)
            .max_connection_idle(Duration::from_secs(30));
        let policy = r#"{"loadBalancingConfig":[{"least_request":{"choiceCount":2}}],
                "methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":3,
                "initialBackoff":"1s","maxBackoff":"1s","backoffMultiplier":1,
                "retryableStatusCodes":["UNAVAILABLE"]}}]}"#;
        let channel = test_channel(addr, config, policy, resolved, scheme).await;
        let ended = Arc::new(tokio::sync::Notify::new());
        let channel = channel
            .byte_budget(1024)
            .observer(BackoffObserver(ended.clone()));
        let mut message = crate::HelloRequest::new();
        message.set_name("retrying");
        let mut request = crate::Request::new(message);
        request.set_timeout(if exit == "deadline" {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(5)
        });
        let (handle, task) = if server_stream {
            let call = channel.server_streaming::<_, crate::HelloReply>(
                "/helloworld.Greeter/ServerHello",
                request,
            );
            (
                call.handle(),
                tokio::spawn(async move { call.await.map(|response| Some(response.into_inner())) }),
            )
        } else {
            let call =
                channel.unary::<_, crate::HelloReply>("/helloworld.Greeter/SayHello", request);
            (
                call.handle(),
                tokio::spawn(async move { call.await.map(|_| None) }),
            )
        };
        tokio::time::timeout(Duration::from_secs(2), ended.notified())
            .await
            .expect("first attempt ended");
        assert_eq!(peer.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            attempt_loads(&channel).await,
            (0, 0, 0),
            "{scheme}, {exit}: completed attempt must release routing and connection load before backoff"
        );
        assert_eq!(channel.byte_budget_allocated(), 0);
        let blocked = channel
            .unary::<_, crate::HelloReply>(
                "/helloworld.Greeter/SayHello",
                crate::Request::new(crate::HelloRequest::new()),
            )
            .await
            .expect_err("backoff retains RPC-level admission");
        assert_eq!(blocked.code(), Code::ResourceExhausted);
        if exit == "cancel" {
            handle.cancel();
        }
        if exit == "retry" {
            tokio::time::timeout(Duration::from_secs(2), peer.retry_entered.notified())
                .await
                .expect("retry entered handler");
            assert_eq!(
                attempt_loads(&channel).await,
                if resolved { (0, 1, 1) } else { (1, 1, 0) },
                "next attempt reacquires load"
            );
            peer.release_retry.notify_one();
        }
        let result = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("call ended")
            .expect("call task");
        if exit == "retry" {
            if let Some(mut stream) = result.expect("retry success") {
                assert_eq!(
                    attempt_loads(&channel).await.1,
                    1,
                    "successful stream owns connection lease"
                );
                assert!(stream.message().await.expect("EOF").is_none());
                drop(stream);
            }
            assert_eq!(peer.calls.load(Ordering::SeqCst), 2);
        } else {
            assert_eq!(
                result.expect_err("terminal signal").code(),
                if exit == "cancel" {
                    Code::Cancelled
                } else {
                    Code::DeadlineExceeded
                }
            );
            assert_eq!(peer.calls.load(Ordering::SeqCst), 1);
        }
        assert_eq!(attempt_loads(&channel).await, (0, 0, 0));
        channel
            .unary::<_, crate::HelloReply>(
                "/helloworld.Greeter/SayHello",
                crate::Request::new(crate::HelloRequest::new()),
            )
            .await
            .expect("follow-up after admission release");
        assert_eq!(attempt_loads(&channel).await, (0, 0, 0));
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

#[tokio::test]
async fn unary_backoff_releases_pool_load_and_connection_lease() {
    qualify_backoff_load(false, false, "qgpoolunary").await;
}

#[tokio::test]
async fn server_stream_backoff_releases_pool_load_and_connection_lease() {
    qualify_backoff_load(true, false, "qgpoolstream").await;
}

#[tokio::test]
async fn unary_backoff_releases_least_request_and_connection_lease() {
    qualify_backoff_load(false, true, "qglrunary").await;
}

#[tokio::test]
async fn server_stream_backoff_releases_resolved_connection_lease() {
    qualify_backoff_load(true, true, "qglrstream").await;
}

#[tokio::test(start_paused = true)]
async fn connection_timers_release_the_last_channel_and_preserve_age_grace() {
    for active in [false, true] {
        let config = crate::ChannelConfig::new()
            .max_connection_idle(Duration::from_secs(60))
            .max_connection_age(Duration::from_secs(10))
            .max_connection_age_grace(Duration::from_secs(3));
        let channel = Channel::connect_lazy_with("127.0.0.1:1", config).expect("channel");
        let owner = Arc::downgrade(&channel.inner);
        let busy = crate::keepalive::Busy::new();
        let _lease = active.then(|| crate::keepalive::Busy::start(&busy));
        let (driver, mut stop) = tokio::sync::watch::channel(false);
        {
            let mut slot = channel.inner.slot(0).expect("slot").lock().await;
            slot.busy = Some(busy);
            slot.stop = Some(driver);
            super::timers::arm(&mut slot, config, || {
                super::timers::Owner::Direct(owner.clone(), 0)
            });
        }
        drop(channel);
        assert!(owner.upgrade().is_none());
        if active {
            // Seed zero gives 90% of 10s, then three seconds of grace.
            tokio::time::advance(Duration::from_secs(11)).await;
            assert_eq!(stop.has_changed().ok(), Some(false));
            tokio::time::timeout(Duration::from_secs(2), stop.changed())
                .await
                .expect("age bound")
                .expect("stop");
            assert!(*stop.borrow());
        } else {
            assert!(
                tokio::time::timeout(Duration::from_secs(1), stop.changed())
                    .await
                    .expect("release idle driver")
                    .is_err()
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn late_timer_start_cannot_attach_to_a_replacement_driver() {
    let config = crate::ChannelConfig::new().max_connection_age(Duration::from_secs(1));
    let (driver, mut old) = tokio::sync::watch::channel(false);
    let (next, current) = tokio::sync::watch::channel(false);
    let entry = Arc::new(crate::short_lock::Mutex::new(ConnSlot {
        busy: Some(crate::keepalive::Busy::new()),
        stop: Some(driver),
        ..ConnSlot::default()
    }));
    {
        let mut slot = entry.lock().await;
        super::timers::arm(&mut slot, config, || {
            super::timers::Owner::Entry(Arc::downgrade(&entry))
        });
        // Replace before the spawned timer gets its first poll.
        slot.stop = Some(next);
    }
    assert!(
        tokio::time::timeout(Duration::from_secs(2), old.changed())
            .await
            .expect("old timer retired")
            .is_err()
    );
    assert_eq!(current.has_changed().ok(), Some(false));
}

#[tokio::test(start_paused = true)]
async fn retry_discard_honors_age_grace_and_ignores_stale_generation() {
    let grace = Duration::from_secs(2);
    let config = crate::ChannelConfig::new()
        .max_connection_age(Duration::from_secs(60))
        .max_connection_age_grace(grace);
    let channel = Channel::connect_lazy_with("127.0.0.1:1", config).expect("channel");
    let inner = &channel.inner;
    let slot = inner.slot(0).expect("direct slot");
    let busy = crate::keepalive::Busy::new();
    let _lease = crate::keepalive::Busy::start(&busy);
    let (driver, mut stop) = tokio::sync::watch::channel(false);
    let route = {
        let mut slot = slot.lock().await;
        slot.stop = Some(driver.clone());
        slot.busy = Some(busy);
        super::ConnectionRoute::Direct {
            index: 0,
            generation: slot.r#gen,
        }
    };

    inner.discard_conn(&route).await;
    let (next, next_stop) = tokio::sync::watch::channel(false);
    slot.lock().await.stop = Some(next);
    inner.discard_conn(&route).await;
    assert!(
        tokio::time::timeout(grace / 2, stop.changed())
            .await
            .is_err()
    );
    tokio::time::timeout(grace, stop.changed())
        .await
        .expect("bounded drain")
        .expect("stop");
    assert!(*stop.borrow());
    assert_eq!(next_stop.has_changed().ok(), Some(false));
}

#[tokio::test]
async fn per_core_channels_own_independent_pools() {
    let channels = Channel::connect_per_core("127.0.0.1:1", 4).expect("channels");
    assert_eq!(channels.len(), 4);
    for pair in channels.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(
            !Arc::ptr_eq(&a.inner, &b.inner),
            "per-core channels must not share a pool"
        );
    }
    let err = Channel::connect_per_core("127.0.0.1:1", 0).expect_err("zero cores");
    assert_eq!(err.code(), Code::InvalidArgument);
}

fn tcp(n: u8) -> ResolvedAddress {
    ResolvedAddress::Tcp(format!("10.0.0.{n}:80").parse().expect("addr"))
}

#[tokio::test]
async fn late_watch_updates_cannot_replace_a_new_drivers_first_report() {
    use crate::lb::{HealthSignal, LbPolicy, WeightedRoundRobin};
    let policy = LbPolicy::WeightedRoundRobin(WeightedRoundRobin::from_config(None));
    let addr = tcp(1);
    policy.update(vec![addr.clone()]).await;
    let (driver, old) = tokio::sync::watch::channel(false);
    let entry = Arc::new(crate::short_lock::Mutex::new(ConnSlot {
        address: Some(addr.clone()),
        stop: Some(driver.clone()),
        ..ConnSlot::default()
    }));
    let target = super::HealthTarget::Address {
        policy: policy.clone(),
        addr: addr.clone(),
        slot: Arc::downgrade(&entry),
    };
    assert_eq!(
        super::admit_slot_watch(&entry, &policy, &addr, &old).await,
        Some(true)
    );
    target.report(&old, HealthSignal::Healthy).await;
    assert_eq!(
        super::admit_slot_watch(&entry, &policy, &addr, &old).await,
        Some(false)
    );

    // Keep the old driver alive, as during a graceful handoff.
    let (next, current) = tokio::sync::watch::channel(false);
    {
        let mut slot = entry.lock().await;
        slot.clear_health(&policy).await;
        slot.stop = Some(next);
    }
    assert_eq!(
        super::admit_slot_watch(&entry, &policy, &addr, &old).await,
        None
    );
    assert_eq!(
        super::admit_slot_watch(&entry, &policy, &addr, &current).await,
        Some(true)
    );
    target.report(&old, HealthSignal::Unhealthy).await;
    target.gone(&old).await;
    assert_eq!(policy.health_of(&addr).await, None);

    target.report(&current, HealthSignal::Healthy).await;
    target.report(&old, HealthSignal::Unhealthy).await;
    assert_eq!(policy.health_of(&addr).await, Some(HealthSignal::Healthy));
    target.report(&current, HealthSignal::Unhealthy).await;
    assert_eq!(policy.health_of(&addr).await, Some(HealthSignal::Unhealthy));
    target.gone(&current).await;
    assert!(matches!(policy.pick().await, crate::lb::Pick::Use(_)));
    policy.update(Vec::new()).await;
    assert_eq!(
        super::admit_slot_watch(&entry, &policy, &addr, &current).await,
        None
    );
    drop(driver);
}

#[tokio::test]
async fn watch_admission_rejects_old_slot_owner_before_and_after_new_watch() {
    let policy = crate::lb::RoundRobin::new();
    policy.update(vec![tcp(1)]).await;
    let (_old_driver, old) = tokio::sync::watch::channel(false);
    let (new_driver, new) = tokio::sync::watch::channel(false);
    let entries = crate::short_lock::Mutex::new(std::collections::HashMap::from([(
        tcp(1),
        Arc::new(crate::short_lock::Mutex::new(ConnSlot {
            r#gen: 1,
            stop: Some(new_driver.clone()),
            address: Some(tcp(1)),
            ..ConnSlot::default()
        })),
    )]));
    assert_eq!(
        super::admit_health_watch(&entries, policy.health_core(), &tcp(1), &old).await,
        None
    );
    assert_eq!(
        super::admit_health_watch(&entries, policy.health_core(), &tcp(1), &new).await,
        Some(true)
    );
    policy
        .health_report_from(&tcp(1), &new, crate::lb::HealthSignal::Healthy)
        .await;
    assert_eq!(
        super::admit_health_watch(&entries, policy.health_core(), &tcp(1), &old).await,
        None
    );
    policy.health_gone_from(&tcp(1), &old).await;
    assert_eq!(
        policy.health_of(&tcp(1)).await,
        Some(crate::lb::HealthSignal::Healthy)
    );
    assert_eq!(
        super::admit_health_watch(&entries, policy.health_core(), &tcp(1), &new).await,
        Some(false)
    );
    new_driver.send(true).expect("stop active driver");
    assert_eq!(
        super::admit_health_watch(&entries, policy.health_core(), &tcp(1), &new).await,
        None
    );
}

#[tokio::test]
async fn reconcile_drops_removed_and_stops_live_conns() {
    let picker = ResolverPicker::new(&crate::service_config::LbPolicyConfig::RoundRobin)
        .expect("round robin");
    let table = &picker.table;
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    {
        let mut conns = table.conns.lock().await;
        conns.insert(
            tcp(1),
            Arc::new(crate::short_lock::Mutex::new(ConnSlot {
                r#gen: 3,
                stop: Some(stop_tx),
                address: Some(tcp(1)),
                ..ConnSlot::default()
            })),
        );
        conns.insert(
            tcp(2),
            Arc::new(crate::short_lock::Mutex::new(ConnSlot {
                address: Some(tcp(2)),
                ..ConnSlot::default()
            })),
        );
    }
    reconcile_rr(
        &picker,
        &Resolution::new(vec![tcp(2)], 0),
        Duration::from_millis(1),
    )
    .await;
    // Removed entry is gone; the survivor is untouched.
    let conns = table.conns.lock().await;
    assert!(!conns.contains_key(&tcp(1)));
    assert!(conns.contains_key(&tcp(2)));
    drop(conns);
    // The live connection's driver was stopped: no leak.
    tokio::time::timeout(Duration::from_secs(5), stop_rx.changed())
        .await
        .expect("stop arrives")
        .expect("sender alive");
    assert!(*stop_rx.borrow());
}

#[tokio::test]
async fn reconcile_ignores_never_connected_entries() {
    let picker = ResolverPicker::new(&crate::service_config::LbPolicyConfig::RoundRobin)
        .expect("round robin");
    let table = &picker.table;
    {
        let mut conns = table.conns.lock().await;
        conns.insert(
            tcp(9),
            Arc::new(crate::short_lock::Mutex::new(ConnSlot {
                address: Some(tcp(9)),
                ..ConnSlot::default()
            })),
        );
    }
    reconcile_rr(&picker, &Resolution::empty(0), Duration::from_millis(1)).await;
    assert!(table.conns.lock().await.is_empty());
}
