//! Tower layers around one service and around a router.

#![cfg(feature = "tower")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests"
)]

mod common;

use common::{Echo, name_of, reply, req};
use http::HeaderValue;
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{
    CallLabels, Channel, Code, LifecycleObserver, Request, RequestBody, Response, Router, Rpc,
    RpcService, Server, Service, ServiceExt, Status,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceBuilder;
use tower::layer::layer_fn;
use tower::util::{MapRequestLayer, MapResponseLayer};

struct Other;

impl Service for Other {
    const NAME: &'static str = "demo.Other";

    async fn call(&self, rpc: Rpc) {
        rpc.unary(|_: Request<HelloRequest>| async {
            Ok::<_, Status>(Response::new(HelloReply::new()))
        })
        .await;
    }
}

async fn on(router: Router) -> Channel {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    tokio::spawn(router.serve_listener(listener));
    Channel::connect(addr).await.expect("connect")
}

async fn call(channel: &Channel, path: &'static str) -> Result<(), Status> {
    channel
        .unary::<HelloRequest, HelloReply>(path, Request::new(req("x")))
        .await
        .map(drop)
}

/// Counts requests, whatever they are.
fn count<B>(
    calls: &Arc<AtomicUsize>,
) -> impl Fn(http::Request<B>) -> http::Request<B> + Clone + use<B> {
    let calls = Arc::clone(calls);
    move |request| {
        calls.fetch_add(1, Ordering::Relaxed);
        request
    }
}

#[tokio::test]
async fn a_layer_wraps_only_its_service_for_every_call_shape() {
    let calls = Arc::new(AtomicUsize::new(0));
    let greeter = GreeterServer::new(Echo).layer(MapRequestLayer::new(count(&calls)));
    let channel = on(Router::new().add_service(greeter).add_service(Other)).await;

    call(&channel, "/demo.Other/Call").await.expect("other");
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    let client = GreeterClient::new(channel);
    let big = "y".repeat(2 << 20);
    let answer = client
        .say_hello(Request::new(req(&big)))
        .await
        .expect("unary");
    assert_eq!(name_of(answer.get_ref()), big);

    let (requests, answer) = client.client_hello(Request::new(()));
    for name in ["a", "b", "c"] {
        requests.send(req(name)).await.expect("send");
    }
    drop(requests);
    let answer = answer.await.expect("upload");
    assert_eq!(name_of(answer.get_ref()), "a,b,c");

    let mut stream = client
        .server_hello(Request::new(req("a,b,c")))
        .await
        .expect("download")
        .into_inner();
    let mut seen = Vec::new();
    while let Some(message) = stream.message().await.expect("message") {
        seen.push(name_of(&message));
    }
    assert_eq!(seen, ["a", "b", "c"]);

    // Each reply arrives before the next request is sent.
    let (requests, stream) = client.stream_hello(Request::new(()));
    let mut stream = stream.await.expect("bidi").into_inner();
    for name in ["a", "b"] {
        requests.send(req(name)).await.expect("send");
        let message = stream.message().await.expect("message").expect("reply");
        assert_eq!(name_of(&message), name);
    }
    drop(requests);
    assert!(stream.message().await.expect("end").is_none());
    assert_eq!(calls.load(Ordering::Relaxed), 4);
}

#[derive(Clone, Debug, PartialEq)]
struct FromInterceptor(u32);

#[derive(Clone, Debug, PartialEq)]
struct FromLayer(u32);

struct Inspect;

impl Greeter for Inspect {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        assert_eq!(
            request.extensions().get(),
            Some(&FromInterceptor(1)),
            "interceptor value"
        );
        assert_eq!(
            request.extensions().get(),
            Some(&FromLayer(2)),
            "layer value"
        );
        assert!(request.remote_addr().is_some(), "peer address");
        assert!(request.local_addr().is_some(), "local address");
        assert_eq!(request.metadata().get("x-layer"), Some("yes"));
        assert_eq!(request.metadata().get("x-secret"), None, "removed earlier");
        assert_eq!(request.path(), Some("/helloworld.Greeter/SayHello"));
        Ok(Response::new(reply("seen")))
    }
}

#[tokio::test]
async fn context_passes_through_a_layer_in_both_directions() {
    let layers = ServiceBuilder::new()
        .map_request(|mut request: http::Request<RequestBody>| {
            assert_eq!(request.extensions().get(), Some(&FromInterceptor(1)));
            assert!(!request.headers().contains_key("x-secret"));
            assert_eq!(request.headers()["x-user"], "ann");
            request.extensions_mut().insert(FromLayer(2));
            request
                .headers_mut()
                .insert("x-layer", HeaderValue::from_static("yes"));
            request
        })
        .map_response(|mut response: http::Response<_>| {
            response
                .headers_mut()
                .insert("x-served-by", HeaderValue::from_static("layer"));
            response
        });
    let greeter = GreeterServer::new(Inspect)
        .layer(layers)
        .intercept(|rpc: &mut Rpc| {
            rpc.extensions_mut().insert(FromInterceptor(1));
            rpc.metadata_mut().remove("x-secret");
            Ok(())
        });
    let client = GreeterClient::new(on(Router::new().add_service(greeter)).await);
    let mut request = Request::new(req("x"));
    request.metadata_mut().insert("x-secret", "s").expect("key");
    request.metadata_mut().insert("x-user", "ann").expect("key");
    let answer = client.say_hello(request).await.expect("served");
    assert_eq!(answer.metadata().get("x-served-by"), Some("layer"));
}

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Log {
    fn add(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

struct Observe(Arc<Log>);

impl LifecycleObserver for Observe {
    fn on_server_call_start(&self, call: &CallLabels<'_>) {
        self.0.add(format!("start {}", call.method));
    }

    fn on_server_call_end(&self, _: &CallLabels<'_>, status: &Status, _: Duration) {
        self.0.add(format!("end {:?}", status.code()));
    }
}

/// Answers in place of the service when the request has `x-deny`.
#[derive(Clone)]
struct Deny(RpcService);

impl tower::Service<http::Request<RequestBody>> for Deny {
    type Response = <RpcService as tower::Service<http::Request<RequestBody>>>::Response;
    type Error = Status;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Status>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Status>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<RequestBody>) -> Self::Future {
        if request.headers().contains_key("x-deny") {
            let status = Status::permission_denied("layer says no");
            return Box::pin(async move { Err(status) });
        }
        let call = self.0.call(request);
        Box::pin(async move { Ok(call.await.expect("infallible")) })
    }
}

async fn logged(log: &Log, lines: &[&str]) {
    // The client can see the status just before the server reports it.
    for _ in 0..200 {
        if log.0.lock().unwrap().len() >= lines.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(log.take(), lines);
}

#[tokio::test]
async fn each_call_is_reported_once_whoever_answers_it() {
    let log = Arc::new(Log::default());
    let hooks = Arc::clone(&log);
    let router = Router::new()
        .observer(Observe(Arc::clone(&log)))
        .intercept(move |rpc: &mut Rpc| {
            let log = Arc::clone(&hooks);
            rpc.on_end(move |status| log.add(format!("hook {:?}", status.code())));
            Ok(())
        })
        .add_service(GreeterServer::new(Echo).layer(layer_fn(Deny)));
    let client = GreeterClient::new(on(router).await);

    client
        .say_hello(Request::new(req("x")))
        .await
        .expect("served");
    logged(&log, &["start SayHello", "end Ok", "hook Ok"]).await;

    let mut denied = Request::new(req("x"));
    denied.metadata_mut().insert("x-deny", "1").expect("key");
    let error = client.say_hello(denied).await.expect_err("denied");
    assert_eq!(error.code(), Code::PermissionDenied);
    assert_eq!(error.message(), "layer says no");
    logged(
        &log,
        &[
            "start SayHello",
            "end PermissionDenied",
            "hook PermissionDenied",
        ],
    )
    .await;
}

/// Waits until the call is dropped, then says so.
struct Hang {
    entered: Arc<Notify>,
    dropped: Arc<Notify>,
}

struct NotifyOnDrop(Arc<Notify>);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

impl Greeter for Hang {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        let _dropped = NotifyOnDrop(Arc::clone(&self.dropped));
        self.entered.notify_one();
        std::future::pending().await
    }
}

#[tokio::test]
async fn timeouts_deadlines_and_cancellation_stop_the_handler() {
    let (entered, dropped) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let hang = || Hang {
        entered: Arc::clone(&entered),
        dropped: Arc::clone(&dropped),
    };

    let layer = ServiceBuilder::new().timeout(Duration::from_millis(50));
    let router = Router::new().add_service(GreeterServer::new(hang()).layer(layer));
    let client = GreeterClient::new(on(router).await);
    let error = client
        .say_hello(Request::new(req("x")))
        .await
        .expect_err("timeout");
    assert_eq!(error.code(), Code::DeadlineExceeded);
    entered.notified().await;
    dropped.notified().await;

    let calls = Arc::new(AtomicUsize::new(0));
    let layer = MapRequestLayer::new(count(&calls));
    let router = Router::new().add_service(GreeterServer::new(hang()).layer(layer));
    let client = GreeterClient::new(on(router).await);
    let mut request = Request::new(req("x"));
    request.set_timeout(Duration::from_millis(50));
    let error = client.say_hello(request).await.expect_err("deadline");
    assert_eq!(error.code(), Code::DeadlineExceeded);
    entered.notified().await;
    dropped.notified().await;

    let call =
        tokio::spawn(async move { client.say_hello(Request::new(req("x"))).await.map(drop) });
    entered.notified().await;
    call.abort();
    dropped.notified().await;
}

#[tokio::test]
async fn load_shedding_reports_an_exhausted_resource() {
    let (entered, dropped) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let hang = Hang {
        entered: Arc::clone(&entered),
        dropped,
    };
    let layers = ServiceBuilder::new().load_shed().concurrency_limit(1);
    let router = Router::new().add_service(GreeterServer::new(hang).layer(layers));
    let client = GreeterClient::new(on(router).await);
    let first = client.clone();
    let first =
        tokio::spawn(async move { first.say_hello(Request::new(req("x"))).await.map(drop) });
    entered.notified().await;
    let error = client
        .say_hello(Request::new(req("x")))
        .await
        .expect_err("shed");
    assert_eq!(error.code(), Code::ResourceExhausted);
    first.abort();
}

#[tokio::test]
async fn settings_of_the_service_survive_its_layer() {
    let calls = Arc::new(AtomicUsize::new(0));
    let layer = || MapRequestLayer::new(count::<RequestBody>(&calls));
    let limited = GreeterServer::new(Echo).max_decoding_message_size(64);
    let channel = on(Router::new().add_service(limited.layer(layer()))).await;
    let error = GreeterClient::new(channel)
        .say_hello(Request::new(req(&"x".repeat(100))))
        .await
        .expect_err("too large");
    assert_eq!(error.code(), Code::ResourceExhausted);

    let (_near, far) = tokio::io::duplex(1024);
    let error = Router::new()
        .add_service(GreeterServer::new(Echo).tcp_nodelay(false).layer(layer()))
        .serve_connection(far)
        .await
        .expect_err("refused");
    assert_eq!(error.code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn router_layers_see_every_request_in_order() {
    let log = Arc::new(Log::default());
    let layer = |name: &'static str| {
        let log = Arc::clone(&log);
        MapResponseLayer::new(move |response: http::Response<_>| {
            log.add(name.to_owned());
            response
        })
    };
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .layer(layer("outer"))
        .layer(layer("inner"))
        .add_service(Other);
    let channel = on(router).await;
    for path in ["/helloworld.Greeter/SayHello", "/demo.Other/Call"] {
        call(&channel, path).await.expect("served");
        assert_eq!(log.take(), ["inner", "outer"]);
    }
    let error = call(&channel, "/demo.Missing/Call")
        .await
        .expect_err("none");
    assert_eq!(error.code(), Code::Unimplemented);
    assert_eq!(log.take(), ["inner", "outer"]);
}

#[tokio::test]
async fn a_single_service_server_takes_layers_too() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = GreeterServer::new(Echo).layer(MapRequestLayer::new(count(&calls)));
    let (near, far) = tokio::io::duplex(1 << 16);
    tokio::spawn(Server::new(service).serve_connection(far));
    let channel = Channel::from_io(near, "localhost").await.expect("connect");
    let answer = GreeterClient::new(channel)
        .say_hello(Request::new(req("x")))
        .await
        .expect("served");
    assert_eq!(name_of(answer.get_ref()), "x");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn losing_the_request_extensions_is_an_error() {
    let layer = MapRequestLayer::new(|mut request: http::Request<RequestBody>| {
        request.extensions_mut().clear();
        request
    });
    let router = Router::new().add_service(GreeterServer::new(Echo).layer(layer));
    let error = GreeterClient::new(on(router).await)
        .say_hello(Request::new(req("x")))
        .await
        .expect_err("lost");
    assert_eq!(error.code(), Code::Internal);
    assert!(error.message().contains("extensions"), "{error}");
}

#[cfg(feature = "grpc-web")]
#[tokio::test]
async fn grpc_web_calls_pass_through_layers() {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use tower::ServiceExt as _;

    let calls = Arc::new(AtomicUsize::new(0));
    let service = Router::new()
        .add_service(GreeterServer::new(Echo).layer(MapRequestLayer::new(count(&calls))))
        .into_tower_service();
    let message = pbrs::Serialize::serialize(&req("web")).expect("message");
    let request = http::Request::post("/helloworld.Greeter/SayHello")
        .header("content-type", "application/grpc-web+proto")
        .body(Full::new(
            pbrs_grpc::codec::encode(&message, false).expect("frame"),
        ))
        .expect("request");
    let response = service.oneshot(request).await.expect("response");
    assert_eq!(
        response.headers()["content-type"],
        "application/grpc-web+proto"
    );
    let body: Bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("web"), "{text:?}");
    assert!(
        text.contains("grpc-status:0") || text.contains("grpc-status: 0"),
        "{text:?}"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
