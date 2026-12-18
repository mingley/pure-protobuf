use super::*;

#[tokio::test]
async fn a_client_interceptor_cannot_insert_reserved_metadata() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).intercept(interceptor_reserved_metadata);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

fn interceptor_reserved_metadata(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.metadata_mut()
        .insert("grpc-previous-rpc-attempts", "1")?;
    Ok(())
}

fn reserved_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel).intercept(interceptor_reserved_metadata)
}

fn reserved_channel(channel: Channel) -> Channel {
    channel.intercept(interceptor_reserved_metadata)
}

#[tokio::test]
async fn a_tls_client_interceptor_cannot_insert_reserved_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client =
        GreeterClient::new(tls_channel(addr).await).intercept(interceptor_reserved_metadata);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_cannot_insert_reserved_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_reserved_metadata);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_cannot_insert_reserved_metadata() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let client =
        GreeterClient::new(unix_channel(&path).await).intercept(interceptor_reserved_metadata);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_cannot_insert_reserved_metadata() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_reserved_metadata);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_cannot_insert_reserved_metadata() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_err_on_test_every_shape(&reserved_test(channel(addr).await), Code::InvalidArgument)
        .await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_cannot_insert_reserved_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_err_on_test_every_shape(
        &reserved_test(tls_channel(addr).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_cannot_insert_reserved_metadata() {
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
    assert_err_on_test_every_shape(
        &reserved_test(tls_channel_with(addr, client_tls).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_cannot_insert_reserved_metadata() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_err_on_test_every_shape(
        &reserved_test(unix_channel(&path).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_cannot_insert_reserved_metadata() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    assert_err_on_test_every_shape(
        &reserved_test(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::InvalidArgument,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_cannot_insert_reserved_metadata() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_listener(listener)
    })
    .await;
    assert_reverser_err_every_shape(
        &reserved_channel(channel(addr).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_cannot_insert_reserved_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_reverser_err_every_shape(
        &reserved_channel(tls_channel(addr).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_cannot_insert_reserved_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_err_every_shape(
        &reserved_channel(tls_channel_with(addr, client_tls).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_cannot_insert_reserved_metadata() {
    let (path, _guard, task) = start_unix(move |sock| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_unix(sock)
    });
    assert_reverser_err_every_shape(
        &reserved_channel(unix_channel(&path).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_cannot_insert_reserved_metadata() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_connection(server_io)
    });
    assert_reverser_err_every_shape(
        &reserved_channel(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::InvalidArgument,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).intercept(interceptor_hop_by_hop);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

fn interceptor_hop_by_hop(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.metadata_mut().insert("connection", "close")?;
    Ok(())
}

fn hop_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel).intercept(interceptor_hop_by_hop)
}

fn hop_channel(channel: Channel) -> Channel {
    channel.intercept(interceptor_hop_by_hop)
}

#[tokio::test]
async fn a_tls_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await).intercept(interceptor_hop_by_hop);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_hop_by_hop);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await).intercept(interceptor_hop_by_hop);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_hop_by_hop);
    assert_err_on_every_shape(&client, Code::InvalidArgument).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_err_on_test_every_shape(&hop_test(channel(addr).await), Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_err_on_test_every_shape(&hop_test(tls_channel(addr).await), Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_cannot_insert_hop_by_hop_headers() {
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
    assert_err_on_test_every_shape(
        &hop_test(tls_channel_with(addr, client_tls).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_err_on_test_every_shape(&hop_test(unix_channel(&path).await), Code::InvalidArgument)
        .await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    assert_err_on_test_every_shape(
        &hop_test(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::InvalidArgument,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_listener(listener)
    })
    .await;
    assert_reverser_err_every_shape(&hop_channel(channel(addr).await), Code::InvalidArgument).await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_reverser_err_every_shape(&hop_channel(tls_channel(addr).await), Code::InvalidArgument)
        .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_err_every_shape(
        &hop_channel(tls_channel_with(addr, client_tls).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (path, _guard, task) = start_unix(move |sock| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_unix(sock)
    });
    assert_reverser_err_every_shape(
        &hop_channel(unix_channel(&path).await),
        Code::InvalidArgument,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_cannot_insert_hop_by_hop_headers() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_connection(server_io)
    });
    assert_reverser_err_every_shape(
        &hop_channel(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::InvalidArgument,
    )
    .await;
    server.abort();
}
