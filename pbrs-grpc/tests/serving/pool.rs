use super::*;

fn pool_cfg() -> ChannelConfig {
    ChannelConfig::new().connections(4)
}

async fn assert_pool_serves(channel: Channel) {
    let client = GreeterClient::new(channel);
    echo_every_shape(&client, None).await;
    let mut hs = Vec::new();
    for i in 0..16u32 {
        let c = client.clone();
        hs.push(tokio::spawn(async move {
            let label = format!("n{i}");
            let resp = c.say_hello(Request::new(req(&label))).await.expect("unary");
            name_of(&resp.into_inner())
        }));
    }
    let mut got = Vec::new();
    for h in hs {
        got.push(h.await.expect("join"));
    }
    got.sort();
    let mut want: Vec<String> = (0..16u32).map(|i| format!("n{i}")).collect();
    want.sort();
    assert_eq!(got, want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tls_connection_pool_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_pool_serves(tls_channel_cfg(addr, client_tls, pool_cfg()).await).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mtls_connection_pool_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_pool_serves(tls_channel_cfg(addr, client_tls, pool_cfg()).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unix_connection_pool_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_pool_serves(unix_channel_with(&path, pool_cfg()).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_pool_config_is_still_one_duplex() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io_with(client_io, "localhost", pool_cfg())
        .await
        .expect("from_io");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    server.abort();
}

fn pool_against_cap() -> ChannelConfig {
    refuse_connect_cfg().connections(2)
}

#[tokio::test]
async fn connection_pool_is_refused_when_the_cap_is_hit() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_listener(listener)
    })
    .await;
    let first = channel(addr).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_with(addr, pool_against_cap()).await,
        channel(addr),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_connection_pool_is_refused_when_the_cap_is_hit() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_connection_pool_is_refused_when_the_cap_is_hit() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_connection_pool_is_refused_when_the_cap_is_hit() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_unix(sock)
    });
    let first = unix_channel(&path).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_unix_with(&path, pool_against_cap()).await,
        unix_channel(&path),
    )
    .await;
    task.abort();
}

fn test_conn_cap() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).max_concurrent_connections(1)
}

async fn assert_test_cap_refuses_then_echo(
    first: TestServiceClient,
    second: Result<TestServiceClient, Status>,
    reconnect: impl std::future::Future<Output = TestServiceClient>,
) {
    let err = second.expect_err("pool larger than the accept-loop cap should fail");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(first);
    echo_test_every_shape(&reconnect.await).await;
}

#[tokio::test]
async fn test_service_pool_against_cap_is_unavailable() {
    let (addr, task) = start_tcp(move |listener| test_conn_cap().serve_listener(listener)).await;
    let first = TestServiceClient::new(channel(addr).await);
    assert_test_cap_refuses_then_echo(
        first,
        TestServiceClient::connect_with(addr, pool_against_cap()).await,
        async { TestServiceClient::new(channel(addr).await) },
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_test_service_pool_against_cap_is_unavailable() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_conn_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let first = TestServiceClient::new(tls_channel_with(addr, client_tls.clone()).await);
    assert_test_cap_refuses_then_echo(
        first,
        TestServiceClient::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        async move { TestServiceClient::new(tls_channel_with(addr, client_tls).await) },
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_test_service_pool_against_cap_is_unavailable() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_conn_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let first = TestServiceClient::new(tls_channel_with(addr, client_tls.clone()).await);
    assert_test_cap_refuses_then_echo(
        first,
        TestServiceClient::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        async move { TestServiceClient::new(tls_channel_with(addr, client_tls).await) },
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_test_service_pool_against_cap_is_unavailable() {
    let (path, _guard, task) = start_unix(move |sock| test_conn_cap().serve_unix(sock));
    let first = TestServiceClient::new(unix_channel(&path).await);
    let reconnect_path = path.clone();
    assert_test_cap_refuses_then_echo(
        first,
        TestServiceClient::connect_unix_with(&path, pool_against_cap()).await,
        async move { TestServiceClient::new(unix_channel(&reconnect_path).await) },
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_test_service_pool_config_is_still_one_duplex() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    echo_test_every_shape(
        &TestServiceClient::from_io_with(client_io, "localhost", pool_cfg())
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn reverser_conn_cap() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).max_concurrent_connections(1)
}

fn reverser_mtls_conn_cap() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .max_concurrent_connections(1)
}

async fn assert_reverser_cap_refuses_then_echo(
    first: Channel,
    second: Result<Channel, Status>,
    reconnect: impl std::future::Future<Output = Channel>,
) {
    let err = second.expect_err("pool larger than the accept-loop cap should fail");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(first);
    echo_reverser_every_shape(&reconnect.await).await;
}

#[tokio::test]
async fn reverser_pool_against_cap_is_unavailable() {
    let (addr, task) =
        start_tcp(move |listener| reverser_conn_cap().serve_listener(listener)).await;
    let first = channel(addr).await;
    assert_reverser_cap_refuses_then_echo(
        first,
        Channel::connect_with(addr, pool_against_cap()).await,
        channel(addr),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_pool_against_cap_is_unavailable() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_conn_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_reverser_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_pool_against_cap_is_unavailable() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_conn_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_reverser_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, pool_against_cap(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_pool_against_cap_is_unavailable() {
    let (path, _guard, task) = start_unix(move |sock| reverser_conn_cap().serve_unix(sock));
    let first = unix_channel(&path).await;
    assert_reverser_cap_refuses_then_echo(
        first,
        Channel::connect_unix_with(&path, pool_against_cap()).await,
        unix_channel(&path),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_pool_config_is_still_one_duplex() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_connection(server_io)
    });
    echo_reverser_every_shape(
        &Channel::from_io_with(client_io, "localhost", pool_cfg())
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}
