use super::*;

#[derive(Clone)]
struct Tenant(String);

fn interceptor_stamp_tenant(call: &mut Outgoing<'_>) -> Result<(), Status> {
    let Some(tenant) = call.extensions().get::<Tenant>().cloned() else {
        return Err(Status::internal("missing Tenant"));
    };
    call.metadata_mut().insert("x-tenant", tenant.0)?;
    Ok(())
}

fn require_tenant(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.metadata().get("x-tenant") != Some("acme") {
        return Err(Status::unauthenticated("missing tenant"));
    }
    Ok(())
}

fn with_tenant<T>(mut request: Request<T>) -> Request<T> {
    request.extensions_mut().insert(Tenant("acme".into()));
    request
}

async fn echo_tenant_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(with_tenant(Request::new(req("ada"))))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let mut stream = client
        .server_hello(with_tenant(Request::new(req("ada"))))
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    let (tx, call) = client.client_hello(with_tenant(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let (tx, call) = client.stream_hello(with_tenant(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_err_on_every_shape(client, Code::Internal).await;
}

async fn echo_tenant_test_every_shape(client: &TestServiceClient) {
    client
        .empty_call(with_tenant(Request::new(Empty::new())))
        .await
        .expect("unary");

    let mut stream = client
        .streaming_output_call(with_tenant(Request::new(StreamingOutputCallRequest::new())))
        .await
        .expect("server-stream")
        .into_inner();
    assert!(
        stream.message().await.expect("end").is_none(),
        "empty StreamingOutputCall plan must end"
    );

    let (tx, call) = client.streaming_input_call(with_tenant(Request::new(())));
    tx.close();
    call.await.expect("client-stream");

    let (tx, call) = client.full_duplex_call(with_tenant(Request::new(())));
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "empty FullDuplexCall must end"
    );
    assert_err_on_test_every_shape(client, Code::Internal).await;
}

async fn echo_tenant_reverser_every_shape(channel: &Channel) {
    let reply: HelloReply = channel
        .unary(
            "/demo.Reverser/Reverse",
            with_tenant(Request::new(req("stressed"))),
        )
        .await
        .expect("unary")
        .into_inner();
    assert_eq!(name_of(&reply), "desserts");

    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            with_tenant(Request::new(req("stressed"))),
        )
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Client",
        with_tenant(Request::new(())),
    );
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "desserts");

    let (tx, call) = channel
        .bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", with_tenant(Request::new(())));
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(inbound.message().await.expect("end").is_none());
    assert_reverser_err_every_shape(channel, Code::Internal).await;
}

#[tokio::test]
async fn a_client_interceptor_reads_caller_extensions() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_tenant)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await).intercept(interceptor_stamp_tenant);
    echo_tenant_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_client_interceptor_reads_caller_extensions() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_tenant)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await).intercept(interceptor_stamp_tenant);
    echo_tenant_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_reads_caller_extensions() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_tenant)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_stamp_tenant);
    echo_tenant_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_reads_caller_extensions() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_tenant)
            .serve_unix(sock)
    });
    let client = GreeterClient::new(unix_channel(&path).await).intercept(interceptor_stamp_tenant);
    echo_tenant_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_reads_caller_extensions() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_tenant)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_stamp_tenant);
    echo_tenant_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_reads_caller_extensions() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_tenant)
            .serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await).intercept(interceptor_stamp_tenant);
    echo_tenant_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_reads_caller_extensions() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_tenant)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client =
        TestServiceClient::new(tls_channel(addr).await).intercept(interceptor_stamp_tenant);
    echo_tenant_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_reads_caller_extensions() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_tenant)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = TestServiceClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_stamp_tenant);
    echo_tenant_test_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_reads_caller_extensions() {
    let (path, _guard, task) = start_unix(move |sock| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_tenant)
            .serve_unix(sock)
    });
    let client =
        TestServiceClient::new(unix_channel(&path).await).intercept(interceptor_stamp_tenant);
    echo_tenant_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_reads_caller_extensions() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_tenant)
            .serve_connection(server_io)
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_stamp_tenant);
    echo_tenant_test_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_reads_caller_extensions() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_tenant);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    let channel = channel(addr).await.intercept(interceptor_stamp_tenant);
    echo_tenant_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_reads_caller_extensions() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_tenant);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let channel = tls_channel(addr).await.intercept(interceptor_stamp_tenant);
    echo_tenant_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_reads_caller_extensions() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_tenant);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let channel = tls_channel_with(addr, client_tls)
        .await
        .intercept(interceptor_stamp_tenant);
    echo_tenant_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_reads_caller_extensions() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_tenant);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    let channel = unix_channel(&path)
        .await
        .intercept(interceptor_stamp_tenant);
    echo_tenant_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_reads_caller_extensions() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_tenant);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io")
        .intercept(interceptor_stamp_tenant);
    echo_tenant_reverser_every_shape(&channel).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_the_h2c_scheme() {
    let (addr, listener) = bind().await;
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.metadata().get("x-scheme") != Some("http") {
                    return Err(Status::internal(format!(
                        "x-scheme {:?}",
                        rpc.metadata().get("x-scheme")
                    )));
                }
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(channel(addr).await).intercept(|call: &mut Outgoing<'_>| {
        if call.scheme() != "http" {
            return Err(Status::internal(format!("scheme {}", call.scheme())));
        }
        let scheme = call.scheme();
        call.metadata_mut().set("x-scheme", scheme)?;
        Ok(())
    });
    echo_every_shape(&client, None).await;
    task.abort();
}

#[derive(Clone, Copy)]
struct Trace(&'static str);

fn interceptor_insert_trace(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.extensions_mut().insert(Trace("abc"));
    Ok(())
}

fn interceptor_stamp_trace(call: &mut Outgoing<'_>) -> Result<(), Status> {
    let Some(trace) = call.extensions().get::<Trace>().copied() else {
        return Err(Status::internal("first interceptor did not run"));
    };
    call.metadata_mut().insert("x-trace", trace.0)?;
    Ok(())
}

fn require_trace(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.metadata().get("x-trace") != Some("abc") {
        return Err(Status::invalid_argument("missing trace"));
    }
    Ok(())
}

fn stacked_trace_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel)
        .intercept(interceptor_insert_trace)
        .intercept(interceptor_stamp_trace)
}

#[tokio::test]
async fn client_interceptors_stack_and_share_extensions() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_trace)
            .serve_listener(listener)
    })
    .await;
    echo_every_shape(&stacked_trace_client(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_client_interceptors_stack_and_share_extensions() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_trace)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&stacked_trace_client(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_interceptors_stack_and_share_extensions() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_trace)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &stacked_trace_client(tls_channel_with(addr, client_tls).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_interceptors_stack_and_share_extensions() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_trace)
            .serve_unix(sock)
    });
    echo_every_shape(&stacked_trace_client(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_interceptors_stack_and_share_extensions() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_trace)
            .serve_connection(server_io)
    });
    echo_every_shape(
        &stacked_trace_client(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn stacked_trace_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel)
        .intercept(interceptor_insert_trace)
        .intercept(interceptor_stamp_trace)
}

fn stacked_trace_channel(channel: Channel) -> Channel {
    channel
        .intercept(interceptor_insert_trace)
        .intercept(interceptor_stamp_trace)
}

#[tokio::test]
async fn test_client_interceptors_stack_and_share_extensions() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_trace)
            .serve_listener(listener)
    })
    .await;
    echo_test_every_shape(&stacked_trace_test(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_tls_client_interceptors_stack_and_share_extensions() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_trace)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&stacked_trace_test(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_mtls_client_interceptors_stack_and_share_extensions() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_trace)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_test_every_shape(&stacked_trace_test(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_unix_client_interceptors_stack_and_share_extensions() {
    let (path, _guard, task) = start_unix(move |sock| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_trace)
            .serve_unix(sock)
    });
    echo_test_every_shape(&stacked_trace_test(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_from_io_client_interceptors_stack_and_share_extensions() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_trace)
            .serve_connection(server_io)
    });
    echo_test_every_shape(&stacked_trace_test(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn reverser_client_interceptors_stack_and_share_extensions() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_trace);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    echo_reverser_every_shape(&stacked_trace_channel(channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_tls_client_interceptors_stack_and_share_extensions() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_trace);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    echo_reverser_every_shape(&stacked_trace_channel(tls_channel(addr).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_client_interceptors_stack_and_share_extensions() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_trace);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    echo_reverser_every_shape(&stacked_trace_channel(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_client_interceptors_stack_and_share_extensions() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_trace);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    echo_reverser_every_shape(&stacked_trace_channel(unix_channel(&path).await)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_client_interceptors_stack_and_share_extensions() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_trace);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    echo_reverser_every_shape(&stacked_trace_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    server.abort();
}
