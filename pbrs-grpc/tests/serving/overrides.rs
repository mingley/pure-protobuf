use super::*;

#[tokio::test]
async fn a_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = overlay_after_clear_client(Channel::connect_lazy(addr).expect("lazy"));
    assert_cleared_wait_fails_fast(&client).await;
}

fn overlays_survive_clear(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if call.rpc_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!(
            "rpc_timeout {:?}",
            call.rpc_timeout()
        )));
    }
    if !call.waits_for_ready() {
        return Err(Status::internal("waits_for_ready overlay"));
    }
    if !call.compresses_outbound() {
        return Err(Status::internal("compresses_outbound overlay"));
    }
    if call.gzip_level() != 9 {
        return Err(Status::internal(format!(
            "gzip_level {}",
            call.gzip_level()
        )));
    }
    if call.stream_buffer_size() != 32 {
        return Err(Status::internal(format!(
            "stream_buffer_size {}",
            call.stream_buffer_size()
        )));
    }
    if call.send_buffer_size() != 123_456 {
        return Err(Status::internal(format!(
            "send_buffer_size {}",
            call.send_buffer_size()
        )));
    }
    if call.timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!("timeout {:?}", call.timeout())));
    }
    if !call.wait_for_ready_is_set() || !call.wait_for_ready() {
        return Err(Status::internal("wait-for-ready not filled"));
    }
    if !call.compress_is_set() || !call.compress() {
        return Err(Status::internal("compress not filled"));
    }
    call.clear_timeout();
    call.clear_wait_for_ready();
    call.clear_compress();
    if call.rpc_timeout() != Some(Duration::from_secs(5))
        || !call.waits_for_ready()
        || !call.compresses_outbound()
        || call.gzip_level() != 9
        || call.stream_buffer_size() != 32
        || call.send_buffer_size() != 123_456
    {
        return Err(Status::internal("overlays vanished after clear"));
    }
    Ok(())
}

fn overlay_after_clear_channel(channel: Channel) -> Channel {
    channel
        .timeout(Duration::from_secs(5))
        .wait_for_ready()
        .send_compressed()
        .gzip_compression_level(9)
        .stream_buffer(32)
        .max_send_buffer_size(123_456)
        .intercept(overlays_survive_clear)
}

fn overlay_after_clear_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(overlay_after_clear_channel(channel))
}

async fn assert_cleared_wait_fails_fast(client: &GreeterClient) {
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(client, Code::Unavailable),
    )
    .await
    .expect("cleared wait-for-ready hung");
}

async fn assert_cleared_wait_fails_fast_test(client: &TestServiceClient) {
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_test_every_shape(client, Code::Unavailable),
    )
    .await
    .expect("cleared wait-for-ready hung");
}

async fn assert_cleared_wait_fails_fast_reverser(channel: &Channel) {
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_reverser_err_every_shape(channel, Code::Unavailable),
    )
    .await
    .expect("cleared wait-for-ready hung");
}

#[tokio::test]
async fn a_tls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client =
        overlay_after_clear_client(Channel::connect_tls_lazy(addr, client_tls).expect("lazy"));
    assert_cleared_wait_fails_fast(&client).await;
}

#[tokio::test]
async fn an_mtls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client =
        overlay_after_clear_client(Channel::connect_tls_lazy(addr, client_tls).expect("lazy"));
    assert_cleared_wait_fails_fast(&client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_sees_channel_overlays_after_clear() {
    let (path, _guard) = unix_test_path();
    let client = overlay_after_clear_client(Channel::connect_unix_lazy(&path).expect("lazy"));
    assert_cleared_wait_fails_fast(&client).await;
}

#[tokio::test]
async fn a_from_io_client_interceptor_sees_channel_overlays_after_clear() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = overlay_after_clear_client(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::new(overlay_after_clear_channel(
        Channel::connect_lazy(addr).expect("lazy"),
    ));
    assert_cleared_wait_fails_fast_test(&client).await;
}

#[tokio::test]
async fn a_test_tls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::new(overlay_after_clear_channel(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
    ));
    assert_cleared_wait_fails_fast_test(&client).await;
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::new(overlay_after_clear_channel(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
    ));
    assert_cleared_wait_fails_fast_test(&client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_sees_channel_overlays_after_clear() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::new(overlay_after_clear_channel(
        Channel::connect_unix_lazy(&path).expect("lazy"),
    ));
    assert_cleared_wait_fails_fast_test(&client).await;
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_sees_channel_overlays_after_clear() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    let client = TestServiceClient::new(overlay_after_clear_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ));
    echo_test_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = overlay_after_clear_channel(Channel::connect_lazy(addr).expect("lazy"));
    assert_cleared_wait_fails_fast_reverser(&channel).await;
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel =
        overlay_after_clear_channel(Channel::connect_tls_lazy(addr, client_tls).expect("lazy"));
    assert_cleared_wait_fails_fast_reverser(&channel).await;
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_sees_channel_overlays_after_clear() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel =
        overlay_after_clear_channel(Channel::connect_tls_lazy(addr, client_tls).expect("lazy"));
    assert_cleared_wait_fails_fast_reverser(&channel).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_sees_channel_overlays_after_clear() {
    let (path, _guard) = unix_test_path();
    let channel = overlay_after_clear_channel(Channel::connect_unix_lazy(&path).expect("lazy"));
    assert_cleared_wait_fails_fast_reverser(&channel).await;
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_sees_channel_overlays_after_clear() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    let channel = overlay_after_clear_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    echo_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(GzipProbe).serve_listener(listener)).await;
    let client =
        GreeterClient::new(channel(addr).await.send_compressed()).intercept(reapply_channel_gzip);
    gzip_every_shape(&client).await;
    task.abort();
}

fn reapply_channel_gzip(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if !call.compresses_outbound() {
        return Err(Status::internal("compresses_outbound overlay"));
    }
    call.clear_compress();
    call.set_compress(call.compresses_outbound());
    Ok(())
}

#[tokio::test]
async fn a_tls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(GzipProbe).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(GzipProbe).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    )
    .intercept(reapply_channel_gzip);
    gzip_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = TestServiceClient::new(tls_channel(addr).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = TestServiceClient::new(tls_channel_with(addr, client_tls).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (path, _guard, task) = start_unix(move |sock| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_unix(sock)
    });
    let client = TestServiceClient::new(unix_channel(&path).await.send_compressed())
        .intercept(reapply_channel_gzip);
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_connection(server_io)
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    )
    .intercept(reapply_channel_gzip);
    gzip_test_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_listener(listener)
            .await
            .ok();
    });
    gzip_reverser_every_shape(
        &channel(addr)
            .await
            .send_compressed()
            .intercept(reapply_channel_gzip),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    gzip_reverser_every_shape(
        &tls_channel(addr)
            .await
            .send_compressed()
            .intercept(reapply_channel_gzip),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    );
    let task = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    gzip_reverser_every_shape(
        &tls_channel_with(addr, client_tls)
            .await
            .send_compressed()
            .intercept(reapply_channel_gzip),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_unix(sock)
            .await
            .ok();
    });
    gzip_reverser_every_shape(
        &unix_channel(&path)
            .await
            .send_compressed()
            .intercept(reapply_channel_gzip),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_can_reapply_channel_gzip_after_clear() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let server = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_connection(server_io)
            .await
            .ok();
    });
    gzip_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed()
            .intercept(reapply_channel_gzip),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_message_limits() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = limits_client(channel_with(addr, limits_config()).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

fn limits_config() -> ChannelConfig {
    ChannelConfig::new().message_limits(test_message_limits())
}

fn interceptor_require_limits(call: &mut Outgoing<'_>) -> Result<(), Status> {
    let want = test_message_limits();
    if call.limits() != want {
        return Err(Status::internal(format!("limits {:?}", call.limits())));
    }
    Ok(())
}

fn limits_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel).intercept(interceptor_require_limits)
}

fn limits_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel).intercept(interceptor_require_limits)
}

fn limits_channel(channel: Channel) -> Channel {
    channel.intercept(interceptor_require_limits)
}

#[tokio::test]
async fn a_tls_client_interceptor_sees_message_limits() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let client = limits_client(tls_channel_cfg(addr, client_tls, limits_config()).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_sees_message_limits() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = limits_client(tls_channel_cfg(addr, client_tls, limits_config()).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_sees_message_limits() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let client = limits_client(unix_channel_with(&path, limits_config()).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_sees_message_limits() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = limits_client(
        Channel::from_io_with(client_io, "localhost", limits_config())
            .await
            .expect("from_io"),
    );
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_sees_message_limits() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    echo_test_every_shape(&limits_test(channel_with(addr, limits_config()).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_sees_message_limits() {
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
    echo_test_every_shape(&limits_test(
        tls_channel_cfg(addr, client_tls, limits_config()).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_sees_message_limits() {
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
    echo_test_every_shape(&limits_test(
        tls_channel_cfg(addr, client_tls, limits_config()).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_sees_message_limits() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    echo_test_every_shape(&limits_test(
        unix_channel_with(&path, limits_config()).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_sees_message_limits() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    echo_test_every_shape(&limits_test(
        Channel::from_io_with(client_io, "localhost", limits_config())
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_sees_message_limits() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    echo_reverser_every_shape(&limits_channel(channel_with(addr, limits_config()).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_sees_message_limits() {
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
    let client_tls = client_ca();
    echo_reverser_every_shape(&limits_channel(
        tls_channel_cfg(addr, client_tls, limits_config()).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_sees_message_limits() {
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
    echo_reverser_every_shape(&limits_channel(
        tls_channel_cfg(addr, client_tls, limits_config()).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_sees_message_limits() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    echo_reverser_every_shape(&limits_channel(
        unix_channel_with(&path, limits_config()).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_sees_message_limits() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    echo_reverser_every_shape(&limits_channel(
        Channel::from_io_with(client_io, "localhost", limits_config())
            .await
            .expect("from_io"),
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}
