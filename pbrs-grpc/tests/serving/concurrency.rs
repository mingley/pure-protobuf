use super::*;

fn stream_cap_server() -> GreeterServer<Slow> {
    GreeterServer::new(Slow).max_concurrent_streams(1)
}

fn both_ok(
    a: Result<impl std::fmt::Debug, Status>,
    b: Result<impl std::fmt::Debug, Status>,
    what: &str,
) {
    assert!(
        a.is_ok() && b.is_ok(),
        "{what}: both RPCs must complete under the stream cap, got {a:?} {b:?}"
    );
}

async fn assert_stream_cap(client: &GreeterClient) {
    let started = Instant::now();
    let (a, b) = tokio::join!(
        client.say_hello(Request::new(req("a"))),
        client.say_hello(Request::new(req("b"))),
    );
    both_ok(a, b, "unary");
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "stream cap must serialize Slow unary handlers, got {:?}",
        started.elapsed()
    );

    let started = Instant::now();
    let (c, d) = tokio::join!(client.server_hello(Request::new(req("c"))), async {
        let (tx, call) = client.stream_hello(Request::new(()));
        drop(tx);
        call.await
    });
    both_ok(c, d, "server-stream/bidi");
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "stream cap must serialize Slow streaming handlers, got {:?}",
        started.elapsed()
    );

    let started = Instant::now();
    let (e, f) = tokio::join!(
        async {
            let (tx, call) = client.client_hello(Request::new(()));
            drop(tx);
            call.await
        },
        client.say_hello(Request::new(req("g"))),
    );
    both_ok(e, f, "client-stream");
    assert!(
        started.elapsed() >= Duration::from_millis(300),
        "stream cap must serialize Slow client-stream handlers, got {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extra_rpcs_wait_when_the_stream_cap_is_hit() {
    let (addr, task) =
        start_tcp(move |listener| stream_cap_server().serve_listener(listener)).await;
    assert_stream_cap(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_extra_rpcs_wait_when_the_stream_cap_is_hit() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stream_cap(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_extra_rpcs_wait_when_the_stream_cap_is_hit() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stream_cap(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_extra_rpcs_wait_when_the_stream_cap_is_hit() {
    let (path, _guard, task) = start_unix(move |sock| stream_cap_server().serve_unix(sock));
    assert_stream_cap(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_extra_rpcs_wait_when_the_stream_cap_is_hit() {
    let (client_io, server) =
        start_duplex(move |server_io| stream_cap_server().serve_connection(server_io));
    assert_stream_cap(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn stream_cap_config() -> GreeterServer<Slow> {
    GreeterServer::new(Slow).config(ServerConfig::new().max_concurrent_streams(1))
}

fn stream_cap_router() -> Router {
    Router::new()
        .max_concurrent_streams(1)
        .add_service(GreeterServer::new(Slow))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extra_rpcs_wait_when_the_stream_cap_config_and_router_are_hit() {
    let (addr, task) =
        start_tcp(move |listener| stream_cap_config().serve_listener(listener)).await;
    assert_stream_cap(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| stream_cap_router().serve_listener(listener)).await;
    assert_stream_cap(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_extra_rpcs_wait_when_the_stream_cap_config_and_router_are_hit() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stream_cap(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stream_cap(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_extra_rpcs_wait_when_the_stream_cap_config_and_router_are_hit() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stream_cap(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        stream_cap_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stream_cap(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_extra_rpcs_wait_when_the_stream_cap_config_and_router_are_hit() {
    let (path, _guard, task) = start_unix(move |sock| stream_cap_config().serve_unix(sock));
    assert_stream_cap(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| stream_cap_router().serve_unix(sock));
    assert_stream_cap(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_extra_rpcs_wait_when_the_stream_cap_config_and_router_are_hit() {
    let (client_io, server) =
        start_duplex(move |server_io| stream_cap_config().serve_connection(server_io));
    assert_stream_cap(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io config"),
    ))
    .await;
    server.abort();
    let (client_io, server) =
        start_duplex(move |server_io| stream_cap_router().serve_connection(server_io));
    assert_stream_cap(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io router"),
    ))
    .await;
    server.abort();
}

fn test_header_list_cap() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).max_header_list_size(1024)
}

fn flood_empty() -> Request<Empty> {
    let mut request = Request::new(Empty::new());
    request
        .metadata_mut()
        .insert("x-flood", "v".repeat(4096))
        .expect("meta");
    request
}

async fn assert_test_header_flood_then_echo(flood: TestServiceClient, healthy: TestServiceClient) {
    let _ = tokio::time::timeout(Duration::from_secs(2), flood.empty_call(flood_empty())).await;
    echo_test_every_shape(&healthy).await;
}

#[tokio::test]
async fn test_service_header_list_cap_refuses_oversize_metadata() {
    let (addr, task) =
        start_tcp(move |listener| test_header_list_cap().serve_listener(listener)).await;
    assert_test_header_flood_then_echo(
        TestServiceClient::new(channel(addr).await),
        TestServiceClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_header_list_cap_refuses_oversize_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_header_list_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_test_header_flood_then_echo(
        TestServiceClient::new(tls_channel(addr).await),
        TestServiceClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_header_list_cap_refuses_oversize_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_header_list_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_test_header_flood_then_echo(
        TestServiceClient::new(tls_channel_with(addr, client_tls.clone()).await),
        TestServiceClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_header_list_cap_refuses_oversize_metadata() {
    let (path, _guard, task) = start_unix(move |sock| test_header_list_cap().serve_unix(sock));
    assert_test_header_flood_then_echo(
        TestServiceClient::new(unix_channel(&path).await),
        TestServiceClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_header_list_cap_refuses_oversize_metadata() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        test_header_list_cap().serve_connection(s1).await.ok();
    });
    let flood = TestServiceClient::new(
        Channel::from_io(c1, "localhost")
            .await
            .expect("from_io flood"),
    );
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        test_header_list_cap().serve_connection(s2).await.ok();
    });
    let healthy = TestServiceClient::new(
        Channel::from_io(c2, "localhost")
            .await
            .expect("from_io healthy"),
    );
    assert_test_header_flood_then_echo(flood, healthy).await;
    server1.abort();
    server2.abort();
}

fn client_stream_settings() -> ChannelConfig {
    ChannelConfig::new().max_concurrent_streams(1)
}

fn slow_uncapped() -> GreeterServer<Slow> {
    GreeterServer::new(Slow)
}

async fn assert_client_stream_settings_do_not_serialize(client: &GreeterClient) {
    let started = Instant::now();
    let (a, b) = tokio::join!(
        client.say_hello(Request::new(req("a"))),
        client.say_hello(Request::new(req("b"))),
    );
    both_ok(a, b, "unary");
    assert!(
        started.elapsed() < Duration::from_millis(350),
        "client SETTINGS_MAX_CONCURRENT_STREAMS must not serialize Slow unary handlers, got {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extra_rpcs_do_not_wait_when_client_stream_settings_do_not_serialize() {
    let (addr, task) = start_tcp(move |listener| slow_uncapped().serve_listener(listener)).await;
    assert_client_stream_settings_do_not_serialize(&GreeterClient::new(
        channel_cfg(addr, client_stream_settings()).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_extra_rpcs_do_not_wait_when_client_stream_settings_do_not_serialize() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        slow_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_client_stream_settings_do_not_serialize(&GreeterClient::new(
        tls_channel_cfg(addr, client_tls, client_stream_settings()).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_extra_rpcs_do_not_wait_when_client_stream_settings_do_not_serialize() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        slow_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_client_stream_settings_do_not_serialize(&GreeterClient::new(
        tls_channel_cfg(addr, client_tls, client_stream_settings()).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_extra_rpcs_do_not_wait_when_client_stream_settings_do_not_serialize() {
    let (path, _guard, task) = start_unix(move |sock| slow_uncapped().serve_unix(sock));
    assert_client_stream_settings_do_not_serialize(&GreeterClient::new(
        unix_channel_with(&path, client_stream_settings()).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_extra_rpcs_do_not_wait_when_client_stream_settings_do_not_serialize() {
    let (client_io, server) =
        start_duplex(move |server_io| slow_uncapped().serve_connection(server_io));
    assert_client_stream_settings_do_not_serialize(&GreeterClient::new(
        Channel::from_io_with(client_io, "localhost", client_stream_settings())
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}
