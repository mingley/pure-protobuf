use super::*;

/// A server-streaming handler whose producer stops as soon as reading the
/// request stream fails, which is what almost every real handler does. When the
/// read fails because the deadline expired, the RPC must not look like a clean
/// end of stream.
struct QuietUntilDeadline;

impl pbrs_grpc::Greeter for QuietUntilDeadline {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("quiet"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("quiet"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("quiet"))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = pbrs_grpc::Streaming::channel(4);
        drop(tokio::spawn(async move {
            // Swallows the error and stops, exactly like the reference
            // interop service and most hand-written handlers.
            while let Ok(Some(_)) = inbound.message().await {}
            drop(tx);
        }));
        Ok(Response::new(stream))
    }
}

async fn assert_expired_deadline_is_never_a_clean_end_of_stream(client: &GreeterClient) {
    // Repeat, because the original bug was a coin flip between the deadline
    // firing and the producer stopping.
    for _ in 0..12 {
        let mut request = Request::new(());
        request.set_timeout(Duration::from_millis(5));
        let (tx, call) = client.stream_hello(request);
        tx.send(req("ada")).await.ok();
        let outcome = match call.await {
            Err(status) => Err(status),
            Ok(response) => response.into_inner().message().await,
        };
        match outcome {
            Err(status) => assert_eq!(status.code(), Code::DeadlineExceeded),
            Ok(None) => panic!("an expired deadline must not read as a clean end"),
            Ok(Some(_)) => panic!("the handler sends nothing"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_deadline_is_never_a_clean_end_of_stream() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(QuietUntilDeadline).serve_listener(listener))
            .await;
    assert_expired_deadline_is_never_a_clean_end_of_stream(&GreeterClient::new(
        channel(addr).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_an_expired_deadline_is_never_a_clean_end_of_stream() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(QuietUntilDeadline).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_expired_deadline_is_never_a_clean_end_of_stream(&GreeterClient::new(
        tls_channel(addr).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_an_expired_deadline_is_never_a_clean_end_of_stream() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(QuietUntilDeadline).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_expired_deadline_is_never_a_clean_end_of_stream(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_an_expired_deadline_is_never_a_clean_end_of_stream() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(QuietUntilDeadline).serve_unix(sock));
    assert_expired_deadline_is_never_a_clean_end_of_stream(&GreeterClient::new(
        unix_channel(&path).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_an_expired_deadline_is_never_a_clean_end_of_stream() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(QuietUntilDeadline).serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_expired_deadline_is_never_a_clean_end_of_stream(&GreeterClient::new(channel)).await;
    server.abort();
}

struct SeesDeadline;

impl Greeter for SeesDeadline {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        sees_deadline(&request).await?;
        Ok(Response::new(common::reply(common::name_of_request(
            request.get_ref(),
        ))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        sees_deadline(&request).await?;
        Ok(Response::new(common::reply("ada")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        sees_deadline(&request).await?;
        Ok(echo_named_stream(common::name_of_request(
            request.get_ref(),
        )))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        sees_deadline(&request).await?;
        Ok(echo_named_stream("ada".into()))
    }
}

async fn assert_handler_deadline_elapses(client: &GreeterClient) {
    echo_every_shape(client, Some(Duration::from_millis(200))).await;
}

#[tokio::test(start_paused = true)]
async fn a_handler_deadline_is_an_instant_that_elapses() {
    let (addr, listener) = bind().await;
    let probe = Arc::new(FixtureHandlerProbe::default());
    let service = ProbedFixtureGreeter {
        inner: SeesDeadline,
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(service)
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(channel(addr), "connect").await);
    let mut echo = std::pin::pin!(assert_handler_deadline_elapses(&client));
    for expected in 1..=4 {
        await_fixture_admission(echo.as_mut(), &probe, expected).await;
        // Each handler still receives 200ms and sleeps 50ms. Advance only
        // after that handler has registered its sleep, keeping I/O time frozen.
        tokio::time::advance(Duration::from_millis(50)).await;
    }
    drive_frozen_fixture(echo, "four successful deadline-bearing calls").await;
    assert_eq!(probe.dropped.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_tls_handler_deadline_is_an_instant_that_elapses() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesDeadline).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_handler_deadline_elapses(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_handler_deadline_is_an_instant_that_elapses() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesDeadline).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_handler_deadline_elapses(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_handler_deadline_is_an_instant_that_elapses() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(SeesDeadline).serve_unix(sock));
    assert_handler_deadline_elapses(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_handler_deadline_is_an_instant_that_elapses() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(SeesDeadline).serve_connection(server_io));
    assert_handler_deadline_elapses(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn interceptor_see_client_deadline(rpc: &mut Rpc) -> Result<(), Status> {
    let peer = rpc.peer_timeout();
    if peer != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!("peer timeout {peer:?}")));
    }
    rpc.set_timeout(Duration::from_secs(1));
    let effective = rpc.effective_timeout();
    if effective != Some(Duration::from_secs(1)) {
        return Err(Status::internal(format!("effective {effective:?}")));
    }
    let Some(deadline) = rpc.deadline() else {
        return Err(Status::internal("missing deadline"));
    };
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining > Duration::from_secs(1) {
        return Err(Status::internal(format!(
            "remaining too long {remaining:?}"
        )));
    }
    if remaining.is_zero() {
        return Err(Status::internal("deadline already passed"));
    }
    Ok(())
}

fn interceptor_require_no_deadline(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.peer_timeout().is_some() {
        return Err(Status::internal("unexpected peer timeout"));
    }
    if rpc.rpc_timeout().is_some() {
        return Err(Status::internal("unexpected server timeout overlay"));
    }
    if rpc.effective_timeout().is_some() {
        return Err(Status::internal("unexpected effective timeout"));
    }
    if rpc.deadline().is_some() {
        return Err(Status::internal("unexpected deadline"));
    }
    Ok(())
}

#[tokio::test]
async fn a_server_interceptor_cannot_extend_the_client_deadline() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_millis(50)),
        Duration::from_millis(150),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_cannot_extend_the_client_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_millis(50)),
        Duration::from_millis(150),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_cannot_extend_the_client_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_millis(50)),
        Duration::from_millis(150),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_cannot_extend_the_client_deadline() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .serve_unix(sock)
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_millis(50)),
        Duration::from_millis(150),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_cannot_extend_the_client_deadline() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_millis(50)),
        Duration::from_millis(150),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_server_interceptor_sees_the_client_deadline() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_see_client_deadline)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, Some(Duration::from_secs(5))).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_sees_the_client_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_see_client_deadline)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await);
    echo_every_shape(&client, Some(Duration::from_secs(5))).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_sees_the_client_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_see_client_deadline)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    echo_every_shape(&client, Some(Duration::from_secs(5))).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_sees_the_client_deadline() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(interceptor_see_client_deadline)
            .serve_unix(sock)
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    echo_every_shape(&client, Some(Duration::from_secs(5))).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_sees_the_client_deadline() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(interceptor_see_client_deadline)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    echo_every_shape(&client, Some(Duration::from_secs(5))).await;
    server.abort();
}

#[tokio::test]
async fn a_server_interceptor_sees_a_missing_deadline() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_no_deadline)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_sees_a_missing_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_no_deadline)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_sees_a_missing_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_no_deadline)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_sees_a_missing_deadline() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_no_deadline)
            .serve_unix(sock)
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_sees_a_missing_deadline() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_no_deadline)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    echo_every_shape(&client, None).await;
    server.abort();
}

fn check_server_timeout_overlay<T>(request: &Request<T>) -> Result<(), Status> {
    if request.rpc_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!(
            "rpc_timeout {:?}",
            request.rpc_timeout()
        )));
    }
    if request.peer_timeout() != Some(Duration::from_secs(30)) {
        return Err(Status::internal(format!(
            "peer_timeout {:?}",
            request.peer_timeout()
        )));
    }
    if request.timeout() != Some(Duration::from_secs(1)) {
        return Err(Status::internal(format!("timeout {:?}", request.timeout())));
    }
    Ok(())
}

fn interceptor_see_overlay_and_tighten(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.rpc_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!(
            "rpc overlay {:?}",
            rpc.rpc_timeout()
        )));
    }
    if rpc.peer_timeout() != Some(Duration::from_secs(30)) {
        return Err(Status::internal(format!("peer {:?}", rpc.peer_timeout())));
    }
    if rpc.effective_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!(
            "effective {:?}",
            rpc.effective_timeout()
        )));
    }
    rpc.set_timeout(Duration::from_secs(1));
    if rpc.rpc_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal("overlay vanished after set_timeout"));
    }
    if rpc.timeout() != Some(Duration::from_secs(1)) {
        return Err(Status::internal(format!("cap {:?}", rpc.timeout())));
    }
    if rpc.effective_timeout() != Some(Duration::from_secs(1)) {
        return Err(Status::internal(format!(
            "tightened {:?}",
            rpc.effective_timeout()
        )));
    }
    let shown = format!("{rpc:?}");
    if !shown.contains("rpc_timeout: Some(") {
        return Err(Status::internal(format!("rpc debug {shown}")));
    }
    if !shown.contains("path: \"[REDACTED]\"") {
        return Err(Status::internal(format!(
            "unverified path leaked in rpc debug {shown}"
        )));
    }
    Ok(())
}

struct SeesOverlay;

impl Greeter for SeesOverlay {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        check_server_timeout_overlay(&request)?;
        let (msg, parts) = request.into_message_and_parts();
        if parts.rpc_timeout() != Some(Duration::from_secs(5)) {
            return Err(Status::internal(format!(
                "parts rpc_timeout {:?}",
                parts.rpc_timeout()
            )));
        }
        if parts.peer_timeout() != Some(Duration::from_secs(30)) {
            return Err(Status::internal("parts peer_timeout must match Request"));
        }
        if parts.timeout() != Some(Duration::from_secs(1)) {
            return Err(Status::internal("parts timeout must match Request"));
        }
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        check_server_timeout_overlay(&request)?;
        let mut reply = HelloReply::new();
        reply.set_message("overlay");
        Ok(Response::new(reply))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        check_server_timeout_overlay(&request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        check_server_timeout_overlay(&request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

async fn assert_handler_sees_server_timeout_overlay(client: &GreeterClient) {
    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_secs(30));
    let reply = client.say_hello(request).await.expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let mut stream_req = Request::new(());
    stream_req.set_timeout(Duration::from_secs(30));
    let (tx, call) = client.client_hello(stream_req);
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "overlay");
    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_secs(30));
    let _ = client.server_hello(request).await.expect("server-stream");
    let mut stream_req = Request::new(());
    stream_req.set_timeout(Duration::from_secs(30));
    let (tx, call) = client.stream_hello(stream_req);
    tx.close();
    let _ = call.await.expect("bidi");
    assert!(Request::new(req("ada")).rpc_timeout().is_none());
}

#[tokio::test]
async fn interceptors_and_handlers_see_the_server_timeout_overlay() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesOverlay)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_see_overlay_and_tighten)
            .serve_listener(listener)
    })
    .await;
    assert_handler_sees_server_timeout_overlay(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_interceptors_and_handlers_see_the_server_timeout_overlay() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesOverlay)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_see_overlay_and_tighten)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_handler_sees_server_timeout_overlay(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_interceptors_and_handlers_see_the_server_timeout_overlay() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesOverlay)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_see_overlay_and_tighten)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_handler_sees_server_timeout_overlay(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_interceptors_and_handlers_see_the_server_timeout_overlay() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesOverlay)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_see_overlay_and_tighten)
            .serve_unix(sock)
    });
    assert_handler_sees_server_timeout_overlay(&GreeterClient::new(unix_channel(&path).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_interceptors_and_handlers_see_the_server_timeout_overlay() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesOverlay)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_see_overlay_and_tighten)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_handler_sees_server_timeout_overlay(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_server_interceptor_can_reject_with_typed_status_details() {
    let (addr, listener) = bind().await;
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|_rpc: &mut Rpc| {
                let mut info = pbrs_grpc::pb::ErrorInfo::new();
                info.set_reason("API_DISABLED");
                info.set_domain("example.com");
                Err(Status::with_error_details(
                    Code::FailedPrecondition,
                    "api disabled",
                    [pbrs_grpc::Any::pack(&info)?],
                )?)
            })
            .serve_listener(listener)
            .await
            .ok();
    });

    let client = GreeterClient::new(channel(addr).await);
    let unary = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("unary");
    assert_api_disabled(&unary);
    assert_api_disabled(
        &client
            .server_hello(Request::new(req("ada")))
            .await
            .expect_err("server-stream"),
    );
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    assert_api_disabled(&call.await.expect_err("client-stream"));
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    assert_api_disabled(&call.await.expect_err("bidi"));

    task.abort();
}

async fn assert_server_timeout_expires(ch: Channel) {
    assert_deadline_quickly_on_every_shape(
        &GreeterClient::new(ch),
        None,
        Duration::from_millis(150),
    )
    .await;
}

async fn assert_server_timeout_caps(ch: Channel) {
    assert_deadline_quickly_on_every_shape(
        &GreeterClient::new(ch),
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
}

#[tokio::test]
async fn a_server_timeout_expires_when_the_client_sends_none() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .timeout(Duration::from_millis(50))
            .serve_listener(listener)
    })
    .await;
    assert_server_timeout_expires(channel(addr).await).await;
    task.abort();
}

async fn assert_controlled_server_timeout<T>(mut call: Call<T>, probe: &FixtureHandlerProbe) {
    let expected = probe.admitted.load(Ordering::Relaxed) + 1;
    await_fixture_admission(std::pin::Pin::new(&mut call), probe, expected).await;
    tokio::time::advance(Duration::from_millis(49)).await;
    // On this current-thread runtime, witness another poll of this admitted
    // handler (or its destruction) before checking the lower boundary. Merely
    // polling the client once could miss a prematurely expired server timer.
    await_fixture_repoll(probe, expected).await;
    assert_eq!(probe.dropped.load(Ordering::Relaxed), expected - 1);
    assert_fixture_pending(std::pin::Pin::new(&mut call)).await;
    tokio::time::advance(Duration::from_millis(2)).await;
    let err = drive_frozen_fixture(call, "server's 50ms timeout")
        .await
        .err()
        .expect("expected server deadline");
    assert_eq!(err.code(), Code::DeadlineExceeded, "{err}");
    await_fixture_drop(probe, expected).await;
}

#[tokio::test(start_paused = true)]
async fn a_tls_server_timeout_expires_when_the_client_sends_none() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let probe = Arc::new(FixtureHandlerProbe::default());
    let service = ProbedFixtureGreeter {
        inner: Slow,
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(service)
            .timeout(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(tls_channel(addr), "TLS connect").await);
    assert_controlled_server_timeout(client.say_hello(Request::new(req("ada"))), &probe).await;
    assert_controlled_server_timeout(client.server_hello(Request::new(req("ada"))), &probe).await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_controlled_server_timeout(call, &probe).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_controlled_server_timeout(call, &probe).await;
    drop(tx);
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_timeout_expires_when_the_client_sends_none() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .timeout(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_server_timeout_expires(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_timeout_expires_when_the_client_sends_none() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .timeout(Duration::from_millis(50))
            .serve_unix(sock)
    });
    assert_server_timeout_expires(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_timeout_expires_when_the_client_sends_none() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .timeout(Duration::from_millis(50))
            .serve_connection(server_io)
    });
    assert_server_timeout_expires(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_server_timeout_caps_a_longer_client_deadline() {
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Slow))
            .timeout(Duration::from_millis(50))
            .serve_listener(listener)
    })
    .await;
    assert_server_timeout_caps(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_timeout_caps_a_longer_client_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Slow))
            .timeout(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_server_timeout_caps(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_timeout_caps_a_longer_client_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Slow))
            .timeout(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_server_timeout_caps(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_timeout_caps_a_longer_client_deadline() {
    let (path, _guard, task) = start_unix(move |sock| {
        Router::new()
            .add_service(GreeterServer::new(Slow))
            .timeout(Duration::from_millis(50))
            .serve_unix(sock)
    });
    assert_server_timeout_caps(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_timeout_caps_a_longer_client_deadline() {
    let (client_io, server) = start_duplex(move |server_io| {
        Router::new()
            .add_service(GreeterServer::new(Slow))
            .timeout(Duration::from_millis(50))
            .serve_connection(server_io)
    });
    assert_server_timeout_caps(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

async fn sees_deadline<T>(request: &Request<T>) -> Result<(), Status> {
    let timeout = request
        .timeout()
        .ok_or_else(|| Status::internal("missing timeout duration"))?;
    if timeout < Duration::from_millis(150) || timeout > Duration::from_millis(250) {
        return Err(Status::internal(format!("timeout {timeout:?}")));
    }
    let deadline = request
        .deadline()
        .ok_or_else(|| Status::internal("missing deadline Instant"))?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    if left >= timeout {
        return Err(Status::internal(format!(
            "remaining {left:?} not less than stamped {timeout:?}"
        )));
    }
    if request.timeout() != Some(timeout) {
        return Err(Status::internal("timeout duration must not shrink"));
    }
    Ok(())
}
