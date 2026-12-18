use super::*;

fn server_decode_limits() -> MessageLimits {
    MessageLimits::new().with_max_decoding(16)
}

fn greeter_server_limits() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).message_limits(server_decode_limits())
}

fn greeter_config_limits() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().message_limits(server_decode_limits()))
}

fn greeter_router_limits() -> Router {
    Router::new()
        .message_limits(server_decode_limits())
        .add_service(GreeterServer::new(Echo))
}

fn reverser_plain_limits() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).message_limits(server_decode_limits())
}

fn reverser_mtls_limits() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .message_limits(server_decode_limits())
}

async fn assert_reverser_server_oversize(channel: &Channel) {
    let oversize = req(&"x".repeat(64));
    let err = channel
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(oversize.clone()))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    match channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(oversize.clone()),
        )
        .await
    {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream over the server cap must fail"),
        },
    }
    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    tx.send(oversize.clone()).await.expect("send");
    tx.close();
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    tx.send(oversize).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi over the server cap must fail"),
        },
    }
}

#[tokio::test]
async fn server_message_limits_is_resource_exhausted() {
    let (addr, task) =
        start_tcp(move |listener| greeter_server_limits().serve_listener(listener)).await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| greeter_config_limits().serve_listener(listener)).await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| greeter_router_limits().serve_listener(listener)).await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| reverser_plain_limits().serve_listener(listener)).await;
    assert_reverser_server_oversize(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_server_message_limits_is_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_server_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_config_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_router_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_plain_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_reverser_server_oversize(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_server_message_limits_is_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_server_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_config_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_router_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_server_oversize(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_server_message_limits_is_resource_exhausted() {
    let (path, _guard, task) = start_unix(move |sock| greeter_server_limits().serve_unix(sock));
    assert_greeter_oversize_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| greeter_config_limits().serve_unix(sock));
    assert_greeter_oversize_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| greeter_router_limits().serve_unix(sock));
    assert_greeter_oversize_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| reverser_plain_limits().serve_unix(sock));
    assert_reverser_server_oversize(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_server_message_limits_is_resource_exhausted() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        greeter_server_limits().serve_connection(s1).await.ok();
    });
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        Channel::from_io(c1, "localhost")
            .await
            .expect("from_io wrap"),
    ))
    .await;
    server1.abort();
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        greeter_config_limits().serve_connection(s2).await.ok();
    });
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        Channel::from_io(c2, "localhost")
            .await
            .expect("from_io config"),
    ))
    .await;
    server2.abort();
    let (c3, s3) = duplex_pair();
    let server3 = tokio::spawn(async move {
        greeter_router_limits().serve_connection(s3).await.ok();
    });
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        Channel::from_io(c3, "localhost")
            .await
            .expect("from_io router"),
    ))
    .await;
    server3.abort();
    let (c4, s4) = duplex_pair();
    let server4 = tokio::spawn(async move {
        reverser_plain_limits().serve_connection(s4).await.ok();
    });
    assert_reverser_server_oversize(
        &Channel::from_io(c4, "localhost")
            .await
            .expect("from_io reverser"),
    )
    .await;
    server4.abort();
}

fn server_encode_limits() -> MessageLimits {
    MessageLimits::new().with_max_encoding(16)
}

fn greeter_server_encode_limits() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).message_limits(server_encode_limits())
}

fn greeter_config_encode_limits() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().message_limits(server_encode_limits()))
}

fn test_server_encode_limits() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).message_limits(server_encode_limits())
}

#[tokio::test]
async fn server_message_limits_encode_is_resource_exhausted() {
    let (addr, task) =
        start_tcp(move |listener| greeter_server_encode_limits().serve_listener(listener)).await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| greeter_config_encode_limits().serve_listener(listener)).await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| test_server_encode_limits().serve_listener(listener)).await;
    assert_test_oversize_encode_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_server_message_limits_encode_is_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_server_encode_limits().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_config_encode_limits().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_greeter_oversize_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_server_encode_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_test_oversize_encode_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_server_message_limits_encode_is_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_server_encode_limits().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_config_encode_limits().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_server_encode_limits().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_test_oversize_encode_every_shape(&TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_server_message_limits_encode_is_resource_exhausted() {
    let (path, _guard, task) =
        start_unix(move |sock| greeter_server_encode_limits().serve_unix(sock));
    assert_greeter_oversize_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) =
        start_unix(move |sock| greeter_config_encode_limits().serve_unix(sock));
    assert_greeter_oversize_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| test_server_encode_limits().serve_unix(sock));
    assert_test_oversize_encode_every_shape(&TestServiceClient::new(unix_channel(&path).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_server_message_limits_encode_is_resource_exhausted() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        greeter_server_encode_limits()
            .serve_connection(s1)
            .await
            .ok();
    });
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        Channel::from_io(c1, "localhost")
            .await
            .expect("from_io wrap"),
    ))
    .await;
    server1.abort();
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        greeter_config_encode_limits()
            .serve_connection(s2)
            .await
            .ok();
    });
    assert_greeter_oversize_every_shape(&GreeterClient::new(
        Channel::from_io(c2, "localhost")
            .await
            .expect("from_io config"),
    ))
    .await;
    server2.abort();
    let (c3, s3) = duplex_pair();
    let server3 = tokio::spawn(async move {
        test_server_encode_limits().serve_connection(s3).await.ok();
    });
    assert_test_oversize_encode_every_shape(&TestServiceClient::new(
        Channel::from_io(c3, "localhost")
            .await
            .expect("from_io test"),
    ))
    .await;
    server3.abort();
}

fn header_list_cap_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_header_list_size(1024)
}

#[tokio::test]
async fn header_list_cap_refuses_oversize_metadata() {
    let (addr, task) =
        start_tcp(move |listener| header_list_cap_server().serve_listener(listener)).await;
    assert_header_flood_then_echo(
        GreeterClient::new(channel(addr).await),
        GreeterClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_header_list_cap_refuses_oversize_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel(addr).await),
        GreeterClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_header_list_cap_refuses_oversize_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_header_list_cap_refuses_oversize_metadata() {
    let (path, _guard, task) = start_unix(move |sock| header_list_cap_server().serve_unix(sock));
    assert_header_flood_then_echo(
        GreeterClient::new(unix_channel(&path).await),
        GreeterClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_header_list_cap_refuses_oversize_metadata() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        header_list_cap_server().serve_connection(s1).await.ok();
    });
    let flood = GreeterClient::new(Channel::from_io(c1, "localhost").await.expect("flood"));
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        header_list_cap_server().serve_connection(s2).await.ok();
    });
    let healthy = GreeterClient::new(Channel::from_io(c2, "localhost").await.expect("healthy"));
    assert_header_flood_then_echo(flood, healthy).await;
    server1.abort();
    server2.abort();
}

async fn assert_test_combined_message_limits(client: TestServiceClient) {
    assert_test_client_encode_cap(&client.clone().message_limits(encode_message_limits())).await;
    assert_test_client_decode_cap(&client.message_limits(decode_message_limits())).await;
}

async fn test_cfg(addr: SocketAddr, cfg: ChannelConfig) -> TestServiceClient {
    let mut last = None;
    for _ in 0..80 {
        match TestServiceClient::connect_with(addr, cfg).await {
            Ok(client) => return client,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}")
}

async fn test_tls_cfg(addr: SocketAddr, tls: ClientTls, cfg: ChannelConfig) -> TestServiceClient {
    let mut last = None;
    for _ in 0..80 {
        match TestServiceClient::connect_tls_with(addr, cfg, tls.clone()).await {
            Ok(client) => return client,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}")
}

#[cfg(unix)]
async fn test_unix_cfg(path: &std::path::Path, cfg: ChannelConfig) -> TestServiceClient {
    let mut last = None;
    for _ in 0..80 {
        match TestServiceClient::connect_unix_with(path, cfg).await {
            Ok(client) => return client,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}")
}

async fn assert_test_dial_message_limits(encode: TestServiceClient, decode: TestServiceClient) {
    assert_test_client_encode_cap(&encode).await;
    assert_test_client_decode_cap(&decode).await;
}

#[tokio::test]
async fn test_service_message_limits_setter_is_resource_exhausted() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_test_combined_message_limits(TestServiceClient::new(channel(addr).await)).await;
    assert_test_dial_message_limits(
        test_cfg(addr, dial_encode_limits()).await,
        test_cfg(addr, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_message_limits_setter_is_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_ca();
    assert_test_combined_message_limits(TestServiceClient::new(tls_channel(addr).await)).await;
    assert_test_dial_message_limits(
        test_tls_cfg(addr, client_tls.clone(), dial_encode_limits()).await,
        test_tls_cfg(addr, client_tls, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_message_limits_setter_is_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_test_combined_message_limits(TestServiceClient::new(
        tls_channel_with(addr, client_tls.clone()).await,
    ))
    .await;
    assert_test_dial_message_limits(
        test_tls_cfg(addr, client_tls.clone(), dial_encode_limits()).await,
        test_tls_cfg(addr, client_tls, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_message_limits_setter_is_resource_exhausted() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_test_combined_message_limits(TestServiceClient::new(unix_channel(&path).await)).await;
    assert_test_dial_message_limits(
        test_unix_cfg(&path, dial_encode_limits()).await,
        test_unix_cfg(&path, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_message_limits_setter_is_resource_exhausted() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_connection(s1)
            .await
            .ok();
    });
    let live = TestServiceClient::from_io(c1, "localhost")
        .await
        .expect("from_io live");
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_connection(s2)
            .await
            .ok();
    });
    let encode = TestServiceClient::from_io_with(c2, "localhost", dial_encode_limits())
        .await
        .expect("from_io encode");
    let (c3, s3) = duplex_pair();
    let server3 = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_connection(s3)
            .await
            .ok();
    });
    let decode = TestServiceClient::from_io_with(c3, "localhost", dial_decode_limits())
        .await
        .expect("from_io decode");
    assert_test_combined_message_limits(live).await;
    assert_test_dial_message_limits(encode, decode).await;
    server1.abort();
    server2.abort();
    server3.abort();
}
