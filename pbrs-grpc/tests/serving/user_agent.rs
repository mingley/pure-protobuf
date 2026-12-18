use super::*;

#[tokio::test]
async fn a_client_interceptor_sees_the_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_user_agent)
            .serve_listener(listener)
    })
    .await;
    let client = user_agent_client(channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

fn interceptor_stamp_user_agent(call: &mut Outgoing<'_>) -> Result<(), Status> {
    let ua = call.user_agent();
    if !ua.starts_with("inventory/2.1 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("user-agent {ua}")));
    }
    call.metadata_mut().set("x-ua", ua)?;
    Ok(())
}

fn require_stamped_user_agent(rpc: &mut Rpc) -> Result<(), Status> {
    let ua = rpc.metadata().get("user-agent").unwrap_or("");
    let stamped = rpc.metadata().get("x-ua").unwrap_or("");
    if stamped != ua || !ua.starts_with("inventory/2.1 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("ua {ua:?} x-ua {stamped:?}")));
    }
    Ok(())
}

fn user_agent_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_stamp_user_agent)
}

fn user_agent_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_stamp_user_agent)
}

fn user_agent_channel(channel: Channel) -> Channel {
    channel
        .user_agent("inventory/2.1")
        .expect("user-agent")
        .intercept(interceptor_stamp_user_agent)
}

fn interceptor_set_user_agent(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.set_user_agent("override/1.0")?;
    let ua = call.user_agent();
    if !ua.starts_with("override/1.0 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("user-agent {ua}")));
    }
    Ok(())
}

fn require_override_user_agent(rpc: &mut Rpc) -> Result<(), Status> {
    let ua = rpc.metadata().get("user-agent").unwrap_or("");
    if !ua.starts_with("override/1.0 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("ua {ua}")));
    }
    Ok(())
}

fn override_ua_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_set_user_agent)
}

fn override_ua_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_set_user_agent)
}

fn override_ua_channel(channel: Channel) -> Channel {
    channel
        .user_agent("inventory/2.1")
        .expect("user-agent")
        .intercept(interceptor_set_user_agent)
}

fn stamp_ua<T>(mut request: Request<T>) -> Request<T> {
    request.set_user_agent("call-site/1.0").expect("user-agent");
    request
}

fn interceptor_see_call_site_user_agent(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if !call.user_agent_is_set() {
        return Err(Status::internal("user-agent not set"));
    }
    let ua = call.user_agent();
    if !ua.starts_with("call-site/1.0 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("user-agent {ua}")));
    }
    Ok(())
}

fn require_call_site_user_agent(rpc: &mut Rpc) -> Result<(), Status> {
    let ua = rpc.metadata().get("user-agent").unwrap_or("");
    if !ua.starts_with("call-site/1.0 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::internal(format!("ua {ua}")));
    }
    Ok(())
}

fn call_site_ua_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_see_call_site_user_agent)
}

fn interceptor_wins_over_request(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if !call.user_agent_is_set() {
        return Err(Status::internal("expected request override"));
    }
    call.set_user_agent("override/1.0")?;
    Ok(())
}

fn interceptor_wins_ua_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel.user_agent("inventory/2.1").expect("user-agent"))
        .intercept(interceptor_wins_over_request)
}

#[tokio::test]
async fn a_tls_client_interceptor_sees_the_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = user_agent_client(tls_channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_sees_the_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = user_agent_client(tls_channel_with(addr, client_tls).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_sees_the_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_user_agent)
            .serve_unix(sock)
    });
    let client = user_agent_client(unix_channel(&path).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_sees_the_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_user_agent)
            .serve_connection(server_io)
    });
    let client = user_agent_client(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_sees_the_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_user_agent)
            .serve_listener(listener)
    })
    .await;
    echo_test_every_shape(&user_agent_test(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_sees_the_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&user_agent_test(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_sees_the_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_test_every_shape(&user_agent_test(tls_channel_with(addr, client_tls).await)).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_sees_the_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_user_agent)
            .serve_unix(sock)
    });
    echo_test_every_shape(&user_agent_test(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_sees_the_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_user_agent)
            .serve_connection(server_io)
    });
    echo_test_every_shape(&user_agent_test(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_sees_the_user_agent() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    echo_reverser_every_shape(&user_agent_channel(channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_sees_the_user_agent() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    echo_reverser_every_shape(&user_agent_channel(tls_channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_sees_the_user_agent() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_stamped_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    echo_reverser_every_shape(&user_agent_channel(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_sees_the_user_agent() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    echo_reverser_every_shape(&user_agent_channel(unix_channel(&path).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_sees_the_user_agent() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_user_agent);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    echo_reverser_every_shape(&user_agent_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sets_the_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_listener(listener)
    })
    .await;
    echo_every_shape(&override_ua_client(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_client_interceptor_sets_the_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&override_ua_client(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_sets_the_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &override_ua_client(tls_channel_with(addr, client_tls).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_sets_the_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_unix(sock)
    });
    echo_every_shape(&override_ua_client(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_sets_the_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_connection(server_io)
    });
    echo_every_shape(
        &override_ua_client(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_request_sets_the_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_call_site_user_agent)
            .serve_listener(listener)
    })
    .await;
    echo_ua_every_shape(&call_site_ua_client(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_request_sets_the_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_call_site_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_ua_every_shape(&call_site_ua_client(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_request_sets_the_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_call_site_user_agent)
            .serve_connection(server_io)
    });
    echo_ua_every_shape(&call_site_ua_client(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn an_interceptor_user_agent_wins_over_the_request() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_override_user_agent)
            .serve_listener(listener)
    })
    .await;
    echo_ua_every_shape(&interceptor_wins_ua_client(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_sets_the_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_override_user_agent)
            .serve_listener(listener)
    })
    .await;
    echo_test_every_shape(&override_ua_test(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_sets_the_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_override_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&override_ua_test(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_sets_the_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_override_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_test_every_shape(&override_ua_test(tls_channel_with(addr, client_tls).await)).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_sets_the_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_override_user_agent)
            .serve_unix(sock)
    });
    echo_test_every_shape(&override_ua_test(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_sets_the_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_override_user_agent)
            .serve_connection(server_io)
    });
    echo_test_every_shape(&override_ua_test(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_sets_the_user_agent() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_override_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    echo_reverser_every_shape(&override_ua_channel(channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_sets_the_user_agent() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_override_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    echo_reverser_every_shape(&override_ua_channel(tls_channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_sets_the_user_agent() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_override_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    echo_reverser_every_shape(&override_ua_channel(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_sets_the_user_agent() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_override_user_agent);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    echo_reverser_every_shape(&override_ua_channel(unix_channel(&path).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_sets_the_user_agent() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_override_user_agent);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    echo_reverser_every_shape(&override_ua_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test]
async fn tls_outbound_rpcs_send_a_kernel_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_kernel_user_agent(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_outbound_rpcs_send_a_kernel_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_kernel_user_agent(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_outbound_rpcs_send_a_kernel_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_unix(sock)
    });
    assert_kernel_user_agent(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_outbound_rpcs_send_a_kernel_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_connection(server_io)
    });
    assert_kernel_user_agent(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn require_prefixed_user_agent(rpc: &mut Rpc) -> Result<(), Status> {
    let ua = rpc.metadata().get("user-agent").unwrap_or("");
    if !ua.starts_with("inventory/2.1 ") || !ua.contains("pbrs-grpc/") {
        return Err(Status::invalid_argument(format!("user-agent {ua:?}")));
    }
    Ok(())
}

async fn assert_prefixed_user_agent(ch: Channel) {
    let ch = ch.user_agent("inventory/2.1").expect("user-agent");
    echo_every_shape(&GreeterClient::new(ch), None).await;
}

async fn assert_user_agent_not_overridable(ch: Channel) {
    echo_every_shape(
        &GreeterClient::new(ch).intercept(|call: &mut Outgoing<'_>| {
            call.metadata_mut().insert("user-agent", "evil-agent")?;
            Ok(())
        }),
        None,
    )
    .await;
}

async fn echo_ua_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(stamp_ua(Request::new(req("ada"))))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream = client
        .server_hello(stamp_ua(Request::new(req("ada"))))
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(stream.message().await.expect("end").is_none());
    assert!(
        stream.is_terminated(),
        "server-stream fused after end-of-stream"
    );

    let (tx, call) = client.client_hello(stamp_ua(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(stamp_ua(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(inbound.message().await.expect("end").is_none());
    assert!(
        inbound.is_terminated(),
        "bidi inbound fused after end-of-stream"
    );
}

#[tokio::test]
async fn a_prefixed_user_agent_is_sent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_prefixed_user_agent)
            .serve_listener(listener)
    })
    .await;
    assert_prefixed_user_agent(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_prefixed_user_agent_is_sent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_prefixed_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_prefixed_user_agent(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_prefixed_user_agent_is_sent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_prefixed_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_prefixed_user_agent(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_prefixed_user_agent_is_sent() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_prefixed_user_agent)
            .serve_unix(sock)
    });
    assert_prefixed_user_agent(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_prefixed_user_agent_is_sent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_prefixed_user_agent)
            .serve_connection(server_io)
    });
    assert_prefixed_user_agent(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn metadata_cannot_override_the_kernel_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_listener(listener)
    })
    .await;
    assert_user_agent_not_overridable(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_metadata_cannot_override_the_kernel_user_agent() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_user_agent_not_overridable(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_metadata_cannot_override_the_kernel_user_agent() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_user_agent_not_overridable(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_metadata_cannot_override_the_kernel_user_agent() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_unix(sock)
    });
    assert_user_agent_not_overridable(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_metadata_cannot_override_the_kernel_user_agent() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_connection(server_io)
    });
    assert_user_agent_not_overridable(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}
