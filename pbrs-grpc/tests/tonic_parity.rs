//! Tasks a tonic 0.14 user expects to do in a line or two.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{Echo, name_of, name_of_request, reply, req};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{
    Channel, ChannelConfig, ClientTls, Code, Endpoint, Identity, Outgoing, Request, Response,
    Router, Rpc, Server, ServerTls, Service, ServiceExt, Status, Streaming, health,
};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_stream::wrappers::TcpListenerStream;

async fn bind() -> (SocketAddr, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    (listener.local_addr().unwrap(), listener)
}

/// Serve `router` until the returned set is dropped.
async fn start(router: Router) -> (Channel, JoinSet<()>) {
    let (addr, listener) = bind().await;
    let mut tasks = JoinSet::new();
    tasks.spawn(async move { router.serve_listener(listener).await.unwrap() });
    (Channel::connect(addr).await.unwrap(), tasks)
}

fn deny(_: &mut Rpc) -> Result<(), Status> {
    Err(Status::unauthenticated("no token"))
}

async fn say(channel: &Channel, name: &str) -> Result<Response<HelloReply>, Status> {
    GreeterClient::new(channel.clone())
        .say_hello(Request::new(req(name)))
        .await
}

async fn health_code(channel: &Channel) -> Code {
    let answer = health::HealthClient::new(channel.clone())
        .check(Request::new(health::HealthCheckRequest::new()))
        .await;
    answer.map_or_else(|status| status.code(), |_| Code::Ok)
}

struct Slow;
impl Greeter for Slow {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_mounted_server_keeps_its_interceptor_to_itself() {
    let (health, _reporter) = health::service();
    let greeter = Server::new(GreeterServer::new(Echo)).intercept(deny);
    let (channel, _tasks) = start(Router::new().add_service(greeter).add_service(health)).await;
    let denied = say(&channel, "a").await.unwrap_err();
    assert_eq!(denied.code(), Code::Unauthenticated);
    assert_eq!(health_code(&channel).await, Code::Ok);
}

#[tokio::test]
async fn router_and_service_hooks_run_in_that_order() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let note = |name: &'static str| {
        let seen = Arc::clone(&seen);
        move |_: &mut Rpc| {
            seen.lock().unwrap().push(name);
            Ok(())
        }
    };
    let greeter = Server::new(GreeterServer::new(Echo)).intercept(note("service"));
    let router = Router::new().intercept(note("router")).add_service(greeter);
    let (channel, _tasks) = start(router).await;
    say(&channel, "a").await.unwrap();
    assert_eq!(*seen.lock().unwrap(), ["router", "service"]);
}

#[tokio::test]
async fn message_limits_belong_to_one_service() {
    let greeter = || Server::new(GreeterServer::new(Echo));
    let limits = [
        // The router allows more, the service less.
        (
            Router::new(),
            greeter().max_decoding_message_size(100),
            false,
        ),
        // Asking for the default is a choice as well.
        (
            Router::new().max_decoding_message_size(100),
            greeter().max_decoding_message_size(4 << 20),
            true,
        ),
        // A service without settings follows the router.
        (
            Router::new().max_decoding_message_size(100),
            greeter(),
            false,
        ),
    ];
    for (router, greeter, fits) in limits {
        let (channel, _tasks) = start(router.add_service(greeter)).await;
        say(&channel, "small").await.unwrap();
        let large = say(&channel, &"x".repeat(1000)).await;
        match large {
            Ok(_) => assert!(fits),
            Err(status) => {
                assert!(!fits, "{status}");
                assert_eq!(status.code(), Code::ResourceExhausted);
            }
        }
    }
}

#[tokio::test]
async fn a_tuple_member_keeps_its_settings() {
    let greeter = Server::new(GreeterServer::new(Echo))
        .intercept(deny)
        .max_decoding_message_size(100);
    let (health, _reporter) = health::service();
    let (addr, listener) = bind().await;
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        Server::new((greeter, health))
            .serve_listener(listener)
            .await
            .unwrap();
    });
    let channel = Channel::connect(addr).await.unwrap();
    assert_eq!(
        say(&channel, "a").await.unwrap_err().code(),
        Code::Unauthenticated
    );
    assert_eq!(health_code(&channel).await, Code::Ok);
}

#[tokio::test]
async fn the_earlier_of_two_timeouts_wins() {
    const LONG: Duration = Duration::from_secs(3600);
    const SHORT: Duration = Duration::from_millis(50);
    for (router, service) in [(LONG, SHORT), (SHORT, LONG)] {
        let greeter = Server::new(GreeterServer::new(Slow)).timeout(service);
        let (channel, _tasks) = start(Router::new().timeout(router).add_service(greeter)).await;
        let status = say(&channel, "a").await.unwrap_err();
        assert_eq!(status.code(), Code::DeadlineExceeded);
    }
}

#[tokio::test]
async fn a_service_cap_leaves_other_services_alone() {
    let greeter = Server::new(GreeterServer::new(Slow)).max_concurrent_rpcs(1);
    let (health, _reporter) = health::service();
    let (channel, _tasks) = start(Router::new().add_service(greeter).add_service(health)).await;
    let holder = channel.clone();
    let mut held = JoinSet::new();
    held.spawn(async move { say(&holder, "holds the slot").await });
    // Whichever of the two arrives second is refused at once.
    let refused = tokio::select! {
        status = say(&channel, "b") => status,
        status = held.join_next() => status.unwrap().unwrap(),
    };
    assert_eq!(refused.unwrap_err().code(), Code::ResourceExhausted);
    assert_eq!(health_code(&channel).await, Code::Ok);
}

#[tokio::test]
async fn compression_can_differ_per_service() {
    let name = "compressible ".repeat(100);
    let greeter = Server::new(GreeterServer::new(Echo)).send_compressed();
    let (channel, _tasks) = start(Router::new().add_service(greeter)).await;
    let answer = say(&channel, &name).await.unwrap();
    assert_eq!(answer.encoding(), Some("gzip"));
    assert_eq!(name_of(answer.get_ref()), name);

    let greeter = Server::new(GreeterServer::new(Echo)).accept_compressed(false);
    let (channel, _tasks) = start(Router::new().add_service(greeter)).await;
    let status = say(&channel.clone().send_compressed(), &name)
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Unimplemented);
    say(&channel, &name).await.unwrap();
}

#[tokio::test]
async fn a_listener_stream_reports_its_peers() {
    let (addr, listener) = bind().await;
    let service = GreeterServer::new(Echo).intercept(move |rpc: &mut Rpc| {
        let local = rpc.local_addr() == Some(addr);
        let remote = rpc.remote_addr().is_some_and(|peer| peer.ip() == addr.ip());
        if local && remote && rpc.scheme() == Some("http") {
            Ok(())
        } else {
            Err(Status::internal("missing connection facts"))
        }
    });
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(
        service.serve_with_incoming_shutdown(TcpListenerStream::new(listener), async {
            stopped.await.unwrap_or(())
        }),
    );
    let channel = Channel::connect(addr).await.unwrap();
    say(&channel, "a").await.unwrap();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_listener_stream_reports_credentials() {
    let dir = std::env::temp_dir().join(format!("pbrs-parity-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stream.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let service = GreeterServer::new(Echo).intercept(|rpc: &mut Rpc| {
        rpc.peer_cred()
            .map(drop)
            .ok_or_else(|| Status::internal("no credentials"))
    });
    let server = tokio::spawn(
        service.serve_with_incoming(tokio_stream::wrappers::UnixListenerStream::new(listener)),
    );
    let channel = Channel::connect(format!("unix://{}", path.display()))
        .await
        .unwrap();
    say(&channel, "a").await.unwrap();
    server.abort();
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn an_error_item_ends_the_server() {
    let failed = tokio_stream::iter([Err::<TcpStream, _>(std::io::Error::from(
        std::io::ErrorKind::ConnectionRefused,
    ))]);
    let status = GreeterServer::new(Echo)
        .serve_with_incoming(failed)
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Unavailable);
}

#[tokio::test]
async fn a_connector_is_called_again_after_a_disconnect() {
    let current = Arc::new(Mutex::new(None::<SocketAddr>));
    let dials = Arc::new(AtomicUsize::new(0));
    let connector = {
        let (current, dials) = (Arc::clone(&current), Arc::clone(&dials));
        move |uri: http::Uri| {
            assert_eq!(uri, "http://greeter.internal/");
            dials.fetch_add(1, Ordering::SeqCst);
            let addr = *current.lock().unwrap();
            async move {
                match addr {
                    Some(addr) => TcpStream::connect(addr).await.map_err(Status::from),
                    None => Err(Status::permission_denied("no route yet")),
                }
            }
        }
    };
    let serve = || async {
        let (addr, listener) = bind().await;
        *current.lock().unwrap() = Some(addr);
        let mut tasks = JoinSet::new();
        // Aborting the accept loop leaves connections open, so close them by age.
        let greeter = GreeterServer::new(Echo)
            .max_connection_age(Duration::from_millis(100))
            .max_connection_age_grace(Duration::ZERO);
        tasks.spawn(async move { greeter.serve_listener(listener).await.unwrap() });
        tasks
    };
    let endpoint = Endpoint::from_static("http://greeter.internal").unwrap();
    let eager = endpoint.connect_with_redial(connector.clone()).await;
    assert_eq!(eager.unwrap_err().code(), Code::PermissionDenied);

    dials.store(0, Ordering::SeqCst);
    let channel = endpoint.connect_with_connector_lazy(connector).unwrap();
    assert_eq!(dials.load(Ordering::SeqCst), 0);
    let first = serve().await;
    say(&channel, "a").await.unwrap();
    assert_eq!(dials.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(first);
    let _second = serve().await;
    common::until_ok("redial", || say(&channel, "b")).await;
    assert!(dials.load(Ordering::SeqCst) >= 2);
}

#[tokio::test]
async fn a_connector_error_of_any_type_is_unavailable() {
    let channel = Endpoint::from_static("https://greeter.internal")
        .unwrap()
        .connect_with_connector_lazy(|_| async {
            Err::<TcpStream, _>(std::io::Error::other("tunnel is down"))
        })
        .unwrap();
    assert_eq!(channel.scheme(), "https");
    let status = say(&channel, "a").await.unwrap_err();
    assert_eq!(status.code(), Code::Unavailable);
    assert!(status.message().contains("tunnel is down"), "{status}");
}

#[tokio::test]
async fn balanced_endpoints_come_and_go_by_key() {
    struct Named(&'static str);
    impl Greeter for Named {
        async fn say_hello(
            &self,
            _: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            Ok(reply(self.0).into())
        }
    }
    let mut servers = JoinSet::new();
    let mut endpoints = Vec::new();
    for name in ["one", "two"] {
        let (addr, listener) = bind().await;
        servers.spawn(GreeterServer::new(Named(name)).serve_listener(listener));
        endpoints.push(Endpoint::from_shared(format!("http://{addr}")).unwrap());
    }
    let (channel, mut set) = Endpoint::balance_keyed(ChannelConfig::new()).await.unwrap();
    assert!(set.is_empty());
    let empty = say(&channel, "a").await.unwrap_err();
    assert_eq!(empty.code(), Code::Unavailable);

    let ready = channel.clone().wait_for_ready();
    let ask = || async { name_of(say(&ready, "a").await.unwrap().get_ref()) };
    set.insert(1, endpoints[0].clone()).unwrap();
    assert_eq!(ask().await, "one");
    set.insert(2, endpoints[1].clone()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while ask().await != "two" {}
    })
    .await
    .expect("the new endpoint gets calls");
    assert!(set.remove(&1));
    assert!(!set.remove(&1));
    // The update is asynchronous. After it, only the second endpoint answers.
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut streak = 0;
        while streak < 6 {
            streak = if ask().await == "two" { streak + 1 } else { 0 };
        }
    })
    .await
    .expect("the removed endpoint gets no more calls");
    let refused = set
        .insert(
            3,
            Endpoint::from_static("http://a.example")
                .unwrap()
                .tcp_nodelay(false),
        )
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument);
    assert_eq!(set.len(), 1);
}

#[tokio::test]
async fn an_upload_can_come_from_a_stream() {
    let (channel, _tasks) = start(Router::new().add_service(GreeterServer::new(Echo))).await;
    let client = GreeterClient::new(channel);
    let (upload, call) = client.client_hello(Request::new(()));
    let names = tokio_stream::iter(["a", "b", "c"].map(req));
    let (sent, answer) = tokio::join!(upload.send_all(names), call);
    sent.unwrap();
    assert_eq!(name_of(answer.unwrap().get_ref()), "a,b,c");

    let (upload, call) = client.stream_hello(Request::new(()));
    let sending = tokio::spawn(upload.send_all(tokio_stream::iter(["a", "b"].map(req))));
    let replies = call.await.unwrap().into_inner().collect().await.unwrap();
    assert_eq!(replies.iter().map(name_of).collect::<Vec<_>>(), ["a", "b"]);
    sending.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_upload_stops_when_the_peer_is_done() {
    struct Early;
    impl Greeter for Early {
        async fn client_hello(
            &self,
            _: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            Err(Status::failed_precondition("full"))
        }
    }
    let (channel, _tasks) = start(Router::new().add_service(GreeterServer::new(Early))).await;
    let (upload, call) = GreeterClient::new(channel).client_hello(Request::new(()));
    // The source never yields, so only the closed stream can end the upload.
    let endless = tokio_stream::pending::<HelloRequest>();
    let (sent, answer) = tokio::join!(upload.send_all(endless), call);
    assert_eq!(sent.unwrap_err().code(), Code::Cancelled);
    assert_eq!(answer.unwrap_err().code(), Code::FailedPrecondition);
}

#[test]
fn a_status_survives_an_http_response() {
    let mut status = Status::with_details(Code::Aborted, "try later: 50 %", vec![1, 2, 3]);
    status.metadata_mut().insert("x-shard", "7").unwrap();
    let response: http::Response<()> = status.into_http();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "application/grpc");
    let read = Status::from_header_map(response.headers()).unwrap();
    assert_eq!(read.code(), Code::Aborted);
    assert_eq!(read.message(), "try later: 50 %");
    assert_eq!(read.details(), [1, 2, 3]);
    assert_eq!(read.metadata().get("x-shard"), Some("7"));
    assert!(Status::from_header_map(&http::HeaderMap::new()).is_none());
    let mut bad = http::HeaderMap::new();
    bad.insert("grpc-status", "ten".parse().unwrap());
    assert!(Status::from_header_map(&bad).is_none());
}

/// Records which spans exist and which one is entered on this thread.
mod spans {
    use super::{Arc, AtomicUsize, Mutex, Ordering};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata};

    #[derive(Clone, Default)]
    pub struct Spans {
        next: Arc<AtomicUsize>,
        pub entered: Arc<Mutex<Vec<&'static str>>>,
        names: Arc<Mutex<Vec<&'static str>>>,
    }

    impl tracing::Subscriber for Spans {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            metadata.name() == "call"
        }
        fn new_span(&self, span: &Attributes<'_>) -> Id {
            self.names.lock().unwrap().push(span.metadata().name());
            Id::from_u64(self.next.fetch_add(1, Ordering::SeqCst) as u64 + 1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, _: &Event<'_>) {}
        fn enter(&self, id: &Id) {
            let name = self.names.lock().unwrap()[id.into_u64() as usize - 1];
            self.entered.lock().unwrap().push(name);
        }
        fn exit(&self, _: &Id) {
            self.entered.lock().unwrap().pop();
        }
    }
}

#[tokio::test]
async fn a_handler_runs_inside_the_span_of_its_call() {
    #[derive(Clone)]
    struct InSpan(spans::Spans);
    impl InSpan {
        fn check(&self) -> Result<(), Status> {
            match self.0.entered.lock().unwrap().as_slice() {
                ["call"] => Ok(()),
                other => Err(Status::internal(format!("{other:?}"))),
            }
        }
    }
    impl Greeter for InSpan {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            self.check()?;
            tokio::time::sleep(Duration::from_millis(5)).await;
            self.check()?;
            Ok(reply(name_of_request(request.get_ref())).into())
        }
    }
    fn span(rpc: &Rpc) -> tracing::Span {
        tracing::info_span!("call", path = rpc.path())
    }
    let spans = spans::Spans::default();
    let _guard = tracing::subscriber::set_default(spans.clone());
    let greeter = || GreeterServer::new(InSpan(spans.clone()));
    for router in [
        Router::new().trace_fn(span).add_service(greeter()),
        Router::new().add_service(greeter()).trace_fn(span),
        Router::new().add_service(greeter().trace_fn(span)),
        Server::new(greeter()).trace_fn(span).into_router(),
    ] {
        let (channel, _tasks) = start(router).await;
        say(&channel, "a").await.unwrap();
        assert!(spans.entered.lock().unwrap().is_empty());
    }
    let (channel, _tasks) = start(Router::new().add_service(greeter())).await;
    let outside = say(&channel, "a").await.unwrap_err();
    assert_eq!(outside.message(), "[]");
}

#[tokio::test]
async fn a_reporter_takes_the_service_type() {
    let (_health, reporter) = health::service();
    reporter.set_service_not_serving::<GreeterServer<Echo>>();
    let status = reporter.status(<GreeterServer<Echo> as Service>::NAME);
    assert_eq!(status, Some(health::ServingStatus::NotServing));
    reporter.set_service_serving::<GreeterServer<Echo>>();
    let status = reporter.status("helloworld.Greeter");
    assert_eq!(status, Some(health::ServingStatus::Serving));
}

#[tokio::test]
async fn replies_can_come_from_an_iterator() {
    struct Countdown;
    impl Greeter for Countdown {
        async fn server_hello(
            &self,
            _: Request<HelloRequest>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            let replies = (0..300).rev().map(|n: u32| reply(n.to_string()));
            Ok(Streaming::from_messages(replies).into())
        }
    }
    let (channel, _tasks) = start(Router::new().add_service(GreeterServer::new(Countdown))).await;
    let mut stream = GreeterClient::new(channel)
        .server_hello(Request::new(req("")))
        .await
        .unwrap()
        .into_inner();
    let replies = stream.collect().await.unwrap();
    assert_eq!(replies.len(), 300);
    assert_eq!(name_of(&replies[299]), "0");
}

/// The service most tutorials end with: TLS, authentication, health,
/// reflection, a streaming method and a graceful stop.
#[tokio::test]
async fn a_complete_greeter_stays_short() {
    const CA: &str = include_str!("tls_data/ca.crt");
    const CERT: &str = include_str!("tls_data/server.crt");
    const KEY: &str = include_str!("tls_data/server.key");

    fn check_token(rpc: &mut Rpc) -> Result<(), Status> {
        match rpc.metadata().get("authorization") {
            Some("Bearer secret") => Ok(()),
            _ => Err(Status::unauthenticated("missing or wrong token")),
        }
    }

    async fn run(
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        let (health, reporter) = health::service();
        reporter.set_service_serving::<GreeterServer<Echo>>();
        let reflection = pbrs_grpc::reflection::service([pbrs_grpc::hello::FILE_DESCRIPTOR_SET])?;
        Router::new()
            .add_service(GreeterServer::new(Echo).intercept(check_token))
            .add_service(health)
            .add_service(reflection)
            .serve_tls_with_shutdown(
                listener,
                shutdown,
                ServerTls::new(Identity::from_pem(CERT, KEY)?)?,
            )
            .await
    }

    let (addr, listener) = bind().await;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(run(listener, async { stopped.await.unwrap_or(()) }));

    let uri = format!("https://localhost:{}", addr.port());
    let channel = Channel::connect_tls(uri, ClientTls::ca("localhost", CA).unwrap())
        .await
        .unwrap();
    let denied = say(&channel, "a").await.unwrap_err();
    assert_eq!(denied.code(), Code::Unauthenticated);
    assert_eq!(health_code(&channel).await, Code::Ok);

    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        call.metadata_mut().insert("authorization", "Bearer secret")
    });
    let mut replies = client
        .server_hello(Request::new(req("a,b")))
        .await
        .unwrap()
        .into_inner();
    let replies = replies.collect().await.unwrap();
    assert_eq!(replies.iter().map(name_of).collect::<Vec<_>>(), ["a", "b"]);
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
