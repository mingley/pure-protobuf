//! Clients that tonic generates, over an xDS channel.

use super::*;
use http::uri::PathAndQuery;
use std::marker::PhantomData;
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};

struct Pbrs<T>(PhantomData<fn() -> T>);

impl<T> Default for Pbrs<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl Codec for Pbrs<HelloReply> {
    type Encode = HelloRequest;
    type Decode = HelloReply;
    type Encoder = Pbrs<HelloRequest>;
    type Decoder = Self;

    fn encoder(&mut self) -> Self::Encoder {
        Pbrs::default()
    }

    fn decoder(&mut self) -> Self::Decoder {
        Self::default()
    }
}

impl Encoder for Pbrs<HelloRequest> {
    type Item = HelloRequest;
    type Error = tonic::Status;

    fn encode(&mut self, item: HelloRequest, dst: &mut EncodeBuf<'_>) -> Result<(), tonic::Status> {
        pbrs::Serialize::encode(&item, dst).expect("encode");
        Ok(())
    }
}

impl Decoder for Pbrs<HelloReply> {
    type Item = HelloReply;
    type Error = tonic::Status;

    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<HelloReply>, tonic::Status> {
        let bytes = bytes::Buf::copy_to_bytes(src, bytes::Buf::remaining(src));
        Ok(Some(pbrs::Parse::parse_bytes(bytes).expect("parse")))
    }
}

async fn client(channel: &Channel) -> Grpc<Channel> {
    let mut client = Grpc::new(channel.clone());
    client.ready().await.expect("ready");
    client
}

async fn call(
    channel: &Channel,
    request: tonic::Request<HelloRequest>,
) -> Result<String, tonic::Status> {
    let mut client = client(channel).await;
    let reply = client.unary(
        request,
        PathAndQuery::from_static(UNARY),
        Pbrs::<HelloReply>::default(),
    );
    let reply = tokio::time::timeout(Duration::from_secs(10), reply)
        .await
        .expect("the call ends")?;
    Ok(reply.get_ref().message().to_string())
}

fn request(headers: &[(&'static str, &'static str)]) -> tonic::Request<HelloRequest> {
    let mut request = tonic::Request::new(HelloRequest::new());
    for (name, value) in headers {
        request
            .metadata_mut()
            .insert(*name, value.parse().expect("value"));
    }
    request
}

async fn only(mut replies: tonic::Streaming<HelloReply>) -> String {
    let reply = replies.message().await.expect("message").expect("one");
    assert!(replies.message().await.expect("end").is_none());
    reply.message().to_string()
}

#[tokio::test]
async fn routes_every_call_type() {
    let backends = [
        backend("unary").await,
        backend("server").await,
        backend("client").await,
        backend("bidi").await,
    ];
    let plane = ControlPlane::start().await;
    let names = [
        (UNARY, "unary"),
        (SERVER, "server"),
        (CLIENT, "client"),
        (BIDI, "bidi"),
    ];
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    let list = names.map(|(path, name)| {
        let mut action = to_cluster(name);
        action.set_retry_policy(retry.clone());
        route(path, action)
    });
    plane.set([listener("svc", manager()), routes(list)]);
    for ((_, name), backend) in names.iter().zip(&backends) {
        plane.set([cluster(name), endpoints(name, &[backend.address])]);
    }
    let channel = connect(&plane).await;
    assert_eq!(call(&channel, request(&[])).await.expect("unary"), "unary");
    let codec = Pbrs::<HelloReply>::default;
    let input = || tonic::Request::new(tokio_stream::iter([HelloRequest::new()]));
    let replies = client(&channel)
        .await
        .server_streaming(request(&[]), PathAndQuery::from_static(SERVER), codec())
        .await
        .expect("server streaming");
    assert_eq!(only(replies.into_inner()).await, "server");
    let reply = client(&channel)
        .await
        .client_streaming(input(), PathAndQuery::from_static(CLIENT), codec())
        .await
        .expect("client streaming");
    assert_eq!(reply.get_ref().message().to_string(), "client");
    let replies = client(&channel)
        .await
        .streaming(input(), PathAndQuery::from_static(BIDI), codec())
        .await
        .expect("bidi");
    assert_eq!(only(replies.into_inner()).await, "bidi");

    // Policies that tonic bodies cannot honor are still refused.
    let hooked = channel.intercept(|_: &mut crate::Outgoing<'_>| Ok(()));
    let status = call(&hooked, request(&[])).await.expect_err("policy");
    assert_eq!(status.code(), tonic::Code::FailedPrecondition);
}

fn named(name: &str) -> HelloRequest {
    let mut message = HelloRequest::new();
    message.set_name(name);
    message
}

#[tokio::test]
async fn retries_as_the_route_says() {
    let plane = ControlPlane::start().await;
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    retry.set_num_retries(u32_value(2));
    let mut action = to_cluster("flaky");
    action.set_retry_policy(retry);
    let flaky = backend_with("flaky", 2, Duration::ZERO).await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        cluster("flaky"),
        endpoints("flaky", &[flaky.address]),
    ]);
    let channel = connect(&plane).await;
    let reply = call(&channel, request(&[])).await;
    assert_eq!(reply.expect("retried"), "flaky");
    assert_eq!(flaky.calls.load(Ordering::SeqCst), 3);

    // The last error arrives when every attempt fails.
    let down = backend_with("down", u32::MAX, Duration::ZERO).await;
    plane.set([endpoints("flaky", &[down.address])]);
    let limited = async {
        while call(&channel, request(&[])).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), limited)
        .await
        .expect("moves");
    down.calls.store(0, Ordering::SeqCst);
    let status = call(&channel, request(&[])).await.expect_err("down");
    assert_eq!(status.code(), tonic::Code::Unavailable);
    assert_eq!(status.message(), "try again");
    assert_eq!(down.calls.load(Ordering::SeqCst), 3);

    // The deadline covers every attempt.
    let slow = backend_with("slow", u32::MAX, Duration::from_millis(150)).await;
    plane.set([endpoints("flaky", &[slow.address])]);
    let start = tokio::time::Instant::now();
    while slow.calls.load(Ordering::SeqCst) == 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "moves");
        let _failed = call(&channel, request(&[])).await;
    }
    let mut short = request(&[]);
    short.set_timeout(Duration::from_millis(200));
    let start = tokio::time::Instant::now();
    let status = call(&channel, short).await.expect_err("too slow");
    assert_eq!(status.code(), tonic::Code::DeadlineExceeded);
    assert!(start.elapsed() < Duration::from_millis(400));
}

/// Refuses one stream, rejects the next and answers the rest. Counts the
/// attempts that each request says came before it.
async fn refusing(seen: Arc<Mutex<Vec<Option<String>>>>) -> (SocketAddr, Abort) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut conn = h2::server::handshake(socket).await.expect("handshake");
                while let Some(Ok((request, mut respond))) = conn.accept().await {
                    let before = request.headers().get("grpc-previous-rpc-attempts");
                    let before = before.map(|value| value.to_str().expect("text").to_string());
                    let mut seen = seen.lock().await;
                    seen.push(before);
                    let reply =
                        http::Response::builder().header("content-type", "application/grpc");
                    match seen.len() {
                        1 => respond.send_reset(h2::Reason::REFUSED_STREAM),
                        2 => {
                            let reply = reply.header("grpc-status", "14").body(()).expect("reply");
                            respond.send_response(reply, true).expect("reject");
                        }
                        _ => {
                            let reply = reply.body(()).expect("reply");
                            let mut body = respond.send_response(reply, false).expect("answer");
                            body.send_data(bytes::Bytes::from_static(&[0; 5]), false)
                                .expect("message");
                            let mut trailers = http::HeaderMap::new();
                            trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
                            body.send_trailers(trailers).expect("trailers");
                        }
                    }
                }
            });
        }
    });
    (address, Abort(task))
}

#[tokio::test]
async fn a_refused_stream_is_not_an_attempt() {
    let seen = Arc::default();
    let (address, _server) = refusing(Arc::clone(&seen)).await;
    let plane = ControlPlane::start().await;
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    retry.set_num_retries(u32_value(1));
    let mut action = to_cluster("refusing");
    action.set_retry_policy(retry);
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        cluster("refusing"),
        endpoints("refusing", &[address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(call(&channel, request(&[])).await.expect("answered"), "");
    assert_eq!(*seen.lock().await, [None, None, Some("1".to_string())]);
}

#[tokio::test]
async fn retries_an_open_upload() {
    let flaky = backend_with("flaky", 1, Duration::from_millis(50)).await;
    let plane = ControlPlane::start().await;
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    let mut action = to_cluster("flaky");
    action.set_retry_policy(retry);
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        cluster("flaky"),
        endpoints("flaky", &[flaky.address]),
    ]);
    let channel = connect(&plane).await;
    let (tx, input) = tokio::sync::mpsc::channel(4);
    let input = tokio_stream::wrappers::ReceiverStream::new(input);
    let mut client = client(&channel).await;
    let reply = client.client_streaming(
        tonic::Request::new(input),
        PathAndQuery::from_static(CLIENT),
        Pbrs::<HelloReply>::default(),
    );
    let upload = async {
        tx.send(named("-a")).await.expect("open");
        // The second attempt is under way when the rest arrives.
        while flaky.calls.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tx.send(named("-b")).await.expect("open");
        drop(tx);
    };
    let both = async { tokio::join!(reply, upload) };
    let (reply, ()) = tokio::time::timeout(Duration::from_secs(10), both)
        .await
        .expect("the call ends");
    let reply = reply.expect("retried");
    assert_eq!(reply.get_ref().message().to_string(), "flaky-a-b");
}

#[tokio::test]
async fn applies_routes_limits_and_faults() {
    let slow = backend_with("slow", 0, Duration::from_millis(400)).await;
    let fast = backend("fast").await;
    let plane = ControlPlane::start().await;
    let mut limited = eds_cluster("tonic-limited");
    let mut limit = cluster_pb::circuit_breakers::Thresholds::new();
    limit.set_max_requests(u32_value(1));
    let mut breakers = cluster_pb::CircuitBreakers::new();
    breakers.thresholds_mut().push(limit);
    limited.set_circuit_breakers(breakers);
    let to = |name: &str, header: &str, limit: Option<u64>| {
        let mut action = to_cluster(name);
        if let Some(limit) = limit {
            let mut duration = route_pb::route_action::MaxStreamDuration::new();
            duration.set_max_stream_duration(proto_duration(Duration::from_millis(limit)));
            action.set_max_stream_duration(duration);
        }
        let mut route = route("/", action);
        let mut rule = route_pb::HeaderMatcher::new();
        rule.set_name(header);
        rule.set_present_match(true);
        route.match_mut().headers_mut().push(rule);
        route
    };
    let mut abort = fault_pb::FaultAbort::new();
    abort.set_header_abort(fault_pb::fault_abort::HeaderAbort::new());
    abort.set_percentage(percent(100));
    let mut delay = delay_pb::FaultDelay::new();
    delay.set_header_delay(delay_pb::fault_delay::HeaderDelay::new());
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
        routes([
            to("tonic-limited", "slow", None),
            to("tonic-limited", "timed", Some(100)),
            to("fast", "fast", None),
        ]),
        item(Kind::Cluster, "tonic-limited", &limited),
        cluster("fast"),
        endpoints("tonic-limited", &[slow.address]),
        endpoints("fast", &[fast.address]),
    ]);
    let channel = connect(&plane).await;
    let status = call(&channel, request(&[])).await.expect_err("no route");
    assert_eq!(status.code(), tonic::Code::Unavailable);
    assert!(status.message().contains("no xDS route"), "{status}");

    // One place in the cluster, which a finished call gives back.
    let (one, two) = tokio::join!(
        call(&channel, request(&[("slow", "1")])),
        call(&channel, request(&[("slow", "1")]))
    );
    assert_eq!(one.expect("first"), "slow");
    let status = two.expect_err("limited");
    assert_eq!(status.code(), tonic::Code::Unavailable);
    assert!(status.message().contains("too many"), "{status}");
    let status = call(&channel, request(&[("timed", "1")]))
        .await
        .expect_err("route limit");
    assert_eq!(status.code(), tonic::Code::DeadlineExceeded);
    assert_eq!(
        call(&channel, request(&[("slow", "1")]))
            .await
            .expect("free"),
        "slow"
    );

    let start = tokio::time::Instant::now();
    let delay = ("x-envoy-fault-delay-request", "200");
    let reply = call(&channel, request(&[("fast", "1"), delay])).await;
    assert_eq!(reply.expect("delayed"), "fast");
    assert!(start.elapsed() >= Duration::from_millis(200));
    let mut short = request(&[("fast", "1"), delay]);
    short.set_timeout(Duration::from_millis(50));
    let status = call(&channel, short).await.expect_err("too slow");
    assert_eq!(status.code(), tonic::Code::DeadlineExceeded);
    let abort = ("x-envoy-fault-abort-grpc-request", "7");
    let status = call(&channel, request(&[("fast", "1"), abort]))
        .await
        .expect_err("aborted");
    assert_eq!(status.code(), tonic::Code::PermissionDenied);
    assert_eq!(fast.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn reports_load_with_backend_metrics() {
    let good = backend("good").await;
    let bad = backend_with("bad", u32::MAX, Duration::ZERO).await;
    let plane = ControlPlane::start().await;
    let mut near = lrs::reporting("near");
    near.lrs_report_endpoint_metrics_mut()
        .push("cpu_utilization");
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("near"))]),
        item(Kind::Cluster, "near", &near),
        item(
            Kind::Endpoints,
            "near",
            &assignment(
                "near",
                &[(0, "a", 1, &[good.address]), (0, "b", 1, &[bad.address])],
            ),
        ),
    ]);
    let channel = connect(&plane).await;
    let (mut succeeded, mut failed) = (0, 0);
    for _ in 0..10 {
        match call(&channel, request(&[])).await {
            Ok(_) => succeeded += 1,
            Err(_) => failed += 1,
        }
    }
    let reports = &plane.control.reports;
    let mut want = lrs::Totals {
        issued: succeeded,
        succeeded,
        failed: 0,
        active: 0,
    };
    reports.settles("near", "a", want).await;
    want = lrs::Totals {
        issued: failed,
        succeeded: 0,
        failed,
        active: 0,
    };
    reports.settles("near", "b", want).await;
    let measured: u64 = reports
        .stats
        .lock()
        .await
        .iter()
        .flat_map(|report| report.upstream_locality_stats())
        .map(|load| load.cpu_utilization().num_requests_finished_with_metric())
        .sum();
    assert_eq!(measured, succeeded);
}

#[tokio::test]
async fn hashes_a_header() {
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let addresses = backends.each_ref().map(|backend| backend.address);
    let plane = ControlPlane::start().await;
    let mut ring = eds_cluster("ring");
    ring.set_lb_policy(cluster_pb::cluster::LbPolicy::RingHash);
    let mut header = route_pb::route_action::hash_policy::Header::new();
    header.set_header_name("user");
    let mut policy = route_pb::route_action::HashPolicy::new();
    policy.set_header(header);
    let mut action = to_cluster("ring");
    action.hash_policy_mut().push(policy);
    plane.set([
        listener("svc", manager()),
        routes([route("/", action)]),
        item(Kind::Cluster, "ring", &ring),
        endpoints("ring", &addresses),
    ]);
    let channel = connect(&plane).await;
    for user in ["ann", "bob", "cat", "dan"] {
        let mut native = Request::new(HelloRequest::new());
        native.metadata_mut().insert("user", user).expect("header");
        let want = hello(&channel, native).await.expect("native");
        for _ in 0..5 {
            let reply = call(&channel, request(&[("user", user)])).await;
            assert_eq!(reply.expect("tonic"), want);
        }
    }
}

/// Which backend answers, and the cookie it comes with.
async fn drive(
    channel: &Channel,
    path: &'static str,
    cookie: Option<&str>,
) -> Result<(String, Option<String>), tonic::Status> {
    fn with<T>(message: T, cookie: Option<&str>) -> tonic::Request<T> {
        let mut request = tonic::Request::new(message);
        if let Some(cookie) = cookie {
            let value = cookie.parse().expect("value");
            request.metadata_mut().insert("cookie", value);
        }
        request
    }
    let codec = Pbrs::<HelloReply>::default;
    let input = || with(tokio_stream::iter([HelloRequest::new()]), cookie);
    let single = || with(HelloRequest::new(), cookie);
    let target = PathAndQuery::from_static(path);
    let mut client = client(channel).await;
    let done = async {
        let (metadata, answer) = match path {
            UNARY | CLIENT => {
                let reply = if path == UNARY {
                    client.unary(single(), target, codec()).await?
                } else {
                    client.client_streaming(input(), target, codec()).await?
                };
                let answer = reply.get_ref().message().to_string();
                (reply.metadata().clone(), answer)
            }
            _ => {
                let reply = if path == SERVER {
                    client.server_streaming(single(), target, codec()).await?
                } else {
                    client.streaming(input(), target, codec()).await?
                };
                let metadata = reply.metadata().clone();
                (metadata, only(reply.into_inner()).await)
            }
        };
        let values = metadata.get_all("set-cookie");
        let values = values.iter().map(|value| value.to_str().expect("text"));
        Ok((answer, session::pair(values)))
    };
    tokio::time::timeout(Duration::from_secs(10), done)
        .await
        .expect("the call ends")
}

#[tokio::test]
async fn a_session_stays_on_its_backend() {
    for path in [UNARY, SERVER, CLIENT, BIDI] {
        let backends = [
            backend("a").await,
            backend_with("b", 1, Duration::ZERO).await,
            backend("c").await,
        ];
        let plane = ControlPlane::start().await;
        let mut retry = route_pb::RetryPolicy::new();
        retry.set_retry_on("unavailable");
        let mut action = to_cluster("c");
        action.set_retry_policy(retry);
        plane.set([
            session::keeping_sessions(),
            routes([route("/", action)]),
            cluster("c"),
            endpoints("c", &backends.each_ref().map(|backend| backend.address)),
        ]);
        let channel = connect(&plane).await;
        for _ in 0..3 {
            // The cookie names the backend that answered, also after a retry.
            let (first, cookie) = drive(&channel, path, None).await.expect(path);
            let cookie = cookie.expect("a new session");
            for _ in 0..4 {
                let answer = drive(&channel, path, Some(&cookie)).await.expect(path);
                assert_eq!(answer, (first.clone(), None), "{path}");
            }
        }
    }
    // An error starts a session as well, and a retry does not leave it.
    let down = [
        backend_with("a", u32::MAX, Duration::ZERO).await,
        backend_with("b", u32::MAX, Duration::ZERO).await,
    ];
    let plane = ControlPlane::start().await;
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    retry.set_num_retries(u32_value(3));
    let mut action = to_cluster("c");
    action.set_retry_policy(retry);
    plane.set([
        session::keeping_sessions(),
        routes([route("/", action)]),
        cluster("c"),
        endpoints("c", &down.each_ref().map(|backend| backend.address)),
    ]);
    let channel = connect(&plane).await;
    let status = drive(&channel, UNARY, None).await.expect_err("down");
    assert_eq!(status.message(), "try again");
    let cookie = status.metadata().get("set-cookie").expect("cookie");
    let cookie = session::pair([cookie.to_str().expect("text")].into_iter());
    let before = down.each_ref().map(|b| b.calls.load(Ordering::SeqCst));
    let status = drive(&channel, UNARY, cookie.as_deref()).await;
    assert!(
        status
            .expect_err("down")
            .metadata()
            .get("set-cookie")
            .is_none()
    );
    let after = down.each_ref().map(|b| b.calls.load(Ordering::SeqCst));
    let mut calls = [after[0] - before[0], after[1] - before[1]];
    calls.sort_unstable();
    assert_eq!(calls, [0, 4]);
}
