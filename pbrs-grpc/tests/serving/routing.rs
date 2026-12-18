use super::*;

async fn assert_hand_written_serves(channel: Channel, seen: &AtomicUsize) {
    echo_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    assert_unimplemented_path(&channel, "/demo.Reverser/Nope").await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
}

#[tokio::test]
async fn a_hand_written_service_serves_without_generated_code() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    assert_hand_written_serves(channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_hand_written_service_serves_without_generated_code() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_hand_written_serves(tls_channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_hand_written_service_serves_without_generated_code() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    );
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_hand_written_serves(tls_channel_with(addr, client_tls).await, &seen).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_hand_written_service_serves_without_generated_code() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    assert_hand_written_serves(unix_channel(&path).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_hand_written_service_serves_without_generated_code() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    assert_hand_written_serves(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &seen,
    )
    .await;
    server.abort();
}

fn greeter_and_test_router() -> Router {
    Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_service(TestServiceServer::new(InteropTestService))
}

async fn assert_unimplemented_path(channel: &Channel, path: &'static str) {
    let err = channel
        .unary::<HelloRequest, HelloReply>(path, Request::new(req("x")))
        .await
        .expect_err("unary unimplemented");
    assert_eq!(err.code(), Code::Unimplemented, "{path} unary {err}");
    match channel
        .server_streaming::<HelloRequest, HelloReply>(path, Request::new(req("x")))
        .await
    {
        Err(err) => assert_eq!(
            err.code(),
            Code::Unimplemented,
            "{path} server-stream {err}"
        ),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => {
                assert_eq!(
                    err.code(),
                    Code::Unimplemented,
                    "{path} server-stream {err}"
                )
            }
            Ok(_) => panic!("{path} server-stream must be unimplemented"),
        },
    }
    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(path, Request::new(()));
    let err = call.await.expect_err("client-stream unimplemented");
    assert_eq!(
        err.code(),
        Code::Unimplemented,
        "{path} client-stream {err}"
    );
    drop(tx);
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(path, Request::new(()));
    let err = call.await.expect_err("bidi unimplemented");
    assert_eq!(err.code(), Code::Unimplemented, "{path} bidi {err}");
    drop(tx);
}

async fn assert_router_dispatches(channel: Channel) {
    echo_every_shape(&GreeterClient::new(channel.clone()), None).await;
    echo_test_every_shape(&TestServiceClient::new(channel.clone())).await;
    assert_unimplemented_path(&channel, "/nope.Absent/Method").await;
    assert_unimplemented_path(&channel, "/helloworld.Greeter/Nope").await;
}

#[tokio::test]
async fn a_router_dispatches_between_two_services() {
    let (addr, task) =
        start_tcp(move |listener| greeter_and_test_router().serve_listener(listener)).await;
    assert_router_dispatches(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_router_dispatches_between_two_services() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_and_test_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_router_dispatches(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_router_dispatches_between_two_services() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_and_test_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_router_dispatches(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_router_dispatches_between_two_services() {
    let (path, _guard, task) = start_unix(move |sock| greeter_and_test_router().serve_unix(sock));
    assert_router_dispatches(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_router_dispatches_between_two_services() {
    let (client_io, server) =
        start_duplex(move |server_io| greeter_and_test_router().serve_connection(server_io));
    assert_router_dispatches(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn router_reports_its_mounted_services() {
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_service(TestServiceServer::new(InteropTestService));
    let mut names: Vec<&str> = router.service_names().collect();
    names.sort_unstable();
    assert_eq!(names, ["grpc.testing.TestService", "helloworld.Greeter"]);
}

#[tokio::test]
async fn mounting_the_same_service_twice_keeps_the_last() {
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_service(GreeterServer::new(Echo));
    assert_eq!(router.service_names().count(), 1);
}

#[test]
fn add_optional_service_none_is_a_noop() {
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_optional_service(None::<TestServiceServer<InteropTestService>>);
    let mut names: Vec<&str> = router.service_names().collect();
    names.sort_unstable();
    assert_eq!(names, ["helloworld.Greeter"]);
}

#[test]
fn add_optional_service_some_mounts() {
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_optional_service(Some(TestServiceServer::new(InteropTestService)));
    let mut names: Vec<&str> = router.service_names().collect();
    names.sort_unstable();
    assert_eq!(names, ["grpc.testing.TestService", "helloworld.Greeter"]);
}

#[test]
fn add_optional_service_none_does_not_replace() {
    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .add_optional_service(None::<GreeterServer<Echo>>);
    let names: Vec<&str> = router.service_names().collect();
    assert_eq!(names, ["helloworld.Greeter"]);
}

fn last_wins_router() -> Router {
    Router::new()
        .add_service(GreeterServer::new(FailGreeter))
        .add_service(GreeterServer::new(Echo))
}

async fn assert_last_mount_wins(channel: Channel) {
    echo_every_shape(&GreeterClient::new(channel), None).await;
}

#[tokio::test]
async fn a_router_serves_the_last_mount_of_a_service() {
    let (addr, task) = start_tcp(move |listener| last_wins_router().serve_listener(listener)).await;
    assert_last_mount_wins(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_router_serves_the_last_mount_of_a_service() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        last_wins_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_last_mount_wins(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_router_serves_the_last_mount_of_a_service() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        last_wins_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_last_mount_wins(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_router_serves_the_last_mount_of_a_service() {
    let (path, _guard, task) = start_unix(move |sock| last_wins_router().serve_unix(sock));
    assert_last_mount_wins(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_router_serves_the_last_mount_of_a_service() {
    let (client_io, server) =
        start_duplex(move |server_io| last_wins_router().serve_connection(server_io));
    assert_last_mount_wins(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn add_optional_service_none_leaves_that_service_unimplemented() {
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .add_optional_service(None::<TestServiceServer<InteropTestService>>)
            .serve_listener(listener)
    })
    .await;
    let ch = channel(addr).await;
    echo_every_shape(&GreeterClient::new(ch.clone()), None).await;
    assert_unimplemented_path(&ch, "/grpc.testing.TestService/EmptyCall").await;
    task.abort();
}

#[tokio::test]
async fn from_io_add_optional_service_none_leaves_that_service_unimplemented() {
    let (client_io, server) = start_duplex(move |server_io| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .add_optional_service(None::<TestServiceServer<InteropTestService>>)
            .serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    echo_every_shape(&GreeterClient::new(ch.clone()), None).await;
    assert_unimplemented_path(&ch, "/grpc.testing.TestService/EmptyCall").await;
    server.abort();
}

#[tokio::test]
async fn add_optional_service_some_mounts_and_dispatches() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(GreeterServer::new(Echo))
            .add_optional_service(Some(TestServiceServer::new(InteropTestService)))
            .serve_listener(listener)
    })
    .await;
    assert_router_dispatches(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn server_add_optional_service_none_keeps_the_original() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(GreeterServer::new(Echo))
            .add_optional_service(None::<TestServiceServer<InteropTestService>>)
            .serve_listener(listener)
    })
    .await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

/// Answers without ever reading the request stream. Inbound messages are
/// decoded on the handler's task, so a handler that ignores them must still
/// terminate the RPC rather than leaving the client blocked on the window.
struct Deaf;

impl pbrs_grpc::Greeter for Deaf {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("deaf"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut reply = HelloReply::new();
        reply.set_message("ignored your stream");
        Ok(Response::new(reply))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("deaf"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handler_that_ignores_its_request_stream_still_answers() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Deaf).serve_listener(listener)).await;

    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.client_hello(Request::new(()));

    // Push more than fits in any buffer, from another task, so a hang here
    // would show up as the test timing out rather than as a deadlock.
    let sender = tokio::spawn(async move {
        for i in 0..512 {
            if tx.send(req(&format!("n{i}"))).await.is_err() {
                break;
            }
        }
    });

    let reply = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("must not hang")
        .expect("must answer");
    assert_eq!(name_of(reply.get_ref()), "ignored your stream");
    sender.abort();

    let (tx, call) = client.stream_hello(Request::new(()));
    let sender = tokio::spawn(async move {
        for i in 0..512 {
            if tx.send(req(&format!("n{i}"))).await.is_err() {
                break;
            }
        }
    });
    let mut inbound = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("bidi must not hang")
        .expect("bidi must answer")
        .into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "Deaf bidi returns an empty stream without reading inbound"
    );
    sender.abort();
    task.abort();
}

async fn assert_deaf_handler_answers(client: &GreeterClient) {
    let (tx, call) = client.client_hello(Request::new(()));
    let sender = tokio::spawn(async move {
        for i in 0..512 {
            if tx.send(req(&format!("n{i}"))).await.is_err() {
                break;
            }
        }
    });
    let reply = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("must not hang")
        .expect("must answer");
    assert_eq!(name_of(reply.get_ref()), "ignored your stream");
    sender.abort();

    let (tx, call) = client.stream_hello(Request::new(()));
    let sender = tokio::spawn(async move {
        for i in 0..512 {
            if tx.send(req(&format!("n{i}"))).await.is_err() {
                break;
            }
        }
    });
    let mut inbound = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("bidi must not hang")
        .expect("bidi must answer")
        .into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "Deaf bidi returns an empty stream without reading inbound"
    );
    sender.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_handler_that_ignores_its_request_stream_still_answers() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Deaf).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_deaf_handler_answers(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_handler_that_ignores_its_request_stream_still_answers() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Deaf).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_deaf_handler_answers(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_handler_that_ignores_its_request_stream_still_answers() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Deaf).serve_unix(sock));
    assert_deaf_handler_answers(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_handler_that_ignores_its_request_stream_still_answers() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Deaf).serve_connection(server_io));
    assert_deaf_handler_answers(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}
