use super::*;

#[tokio::test]
async fn a_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).intercept(interceptor_fail_before_open);
    assert_err_on_every_shape(&client, Code::FailedPrecondition).await;
    task.abort();
}

fn interceptor_fail_before_open(_: &mut Outgoing<'_>) -> Result<(), Status> {
    Err(Status::failed_precondition("blocked locally"))
}

fn fail_open_test(channel: Channel) -> TestServiceClient {
    TestServiceClient::new(channel).intercept(interceptor_fail_before_open)
}

fn fail_open_channel(channel: Channel) -> Channel {
    channel.intercept(interceptor_fail_before_open)
}

#[tokio::test]
async fn a_tls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client =
        GreeterClient::new(tls_channel(addr).await).intercept(interceptor_fail_before_open);
    assert_err_on_every_shape(&client, Code::FailedPrecondition).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_fail_before_open);
    assert_err_on_every_shape(&client, Code::FailedPrecondition).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let client =
        GreeterClient::new(unix_channel(&path).await).intercept(interceptor_fail_before_open);
    assert_err_on_every_shape(&client, Code::FailedPrecondition).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_fail_before_open);
    assert_err_on_every_shape(&client, Code::FailedPrecondition).await;
    server.abort();
}

#[tokio::test]
async fn a_test_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_err_on_test_every_shape(
        &fail_open_test(channel(addr).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_tls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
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
        &fail_open_test(tls_channel(addr).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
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
        &fail_open_test(tls_channel_with(addr, client_tls).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_err_on_test_every_shape(
        &fail_open_test(unix_channel(&path).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    assert_err_on_test_every_shape(
        &fail_open_test(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::FailedPrecondition,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_reverser_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_listener(listener)
    })
    .await;
    assert_reverser_err_every_shape(
        &fail_open_channel(channel(addr).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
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
        &fail_open_channel(tls_channel(addr).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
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
        &fail_open_channel(tls_channel_with(addr, client_tls).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (path, _guard, task) = start_unix(move |sock| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_unix(sock)
    });
    assert_reverser_err_every_shape(
        &fail_open_channel(unix_channel(&path).await),
        Code::FailedPrecondition,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_can_fail_the_rpc_before_the_stream_opens() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_connection(server_io)
    });
    assert_reverser_err_every_shape(
        &fail_open_channel(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        Code::FailedPrecondition,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn client_interceptors_run_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client = intercept_counts_create(Channel::connect_lazy(addr).expect("lazy"), &ran);
    assert_interceptors_run_on_create(&client, &ran);
}

fn intercept_counts_create(channel: Channel, ran: &Arc<AtomicUsize>) -> GreeterClient {
    let flag = Arc::clone(ran);
    GreeterClient::new(channel).intercept(move |_: &mut Outgoing<'_>| {
        flag.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
}

fn assert_interceptors_run_on_create(client: &GreeterClient, ran: &Arc<AtomicUsize>) {
    let unary = client.say_hello(Request::new(req("ada")));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "unary interceptor must run when the method returns"
    );
    drop(unary);

    let streaming = client.server_hello(Request::new(req("ada")));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        2,
        "server-streaming interceptor must run when the method returns"
    );
    drop(streaming);

    let (tx, call) = client.client_hello(Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        3,
        "client-streaming interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);

    let (tx, call) = client.stream_hello(Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        4,
        "bidi interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);
}

fn intercept_counts_create_test(channel: Channel, ran: &Arc<AtomicUsize>) -> TestServiceClient {
    let flag = Arc::clone(ran);
    TestServiceClient::new(channel).intercept(move |_: &mut Outgoing<'_>| {
        flag.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
}

fn assert_interceptors_run_on_create_test(client: &TestServiceClient, ran: &Arc<AtomicUsize>) {
    let unary = client.empty_call(Request::new(Empty::new()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "unary interceptor must run when the method returns"
    );
    drop(unary);

    let streaming = client.streaming_output_call(Request::new(StreamingOutputCallRequest::new()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        2,
        "server-streaming interceptor must run when the method returns"
    );
    drop(streaming);

    let (tx, call) = client.streaming_input_call(Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        3,
        "client-streaming interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);

    let (tx, call) = client.full_duplex_call(Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        4,
        "bidi interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);
}

fn intercept_counts_create_channel(channel: Channel, ran: &Arc<AtomicUsize>) -> Channel {
    let flag = Arc::clone(ran);
    channel.intercept(move |_: &mut Outgoing<'_>| {
        flag.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
}

fn assert_interceptors_run_on_create_channel(channel: &Channel, ran: &Arc<AtomicUsize>) {
    let unary = channel
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "unary interceptor must run when the method returns"
    );
    drop(unary);

    let streaming = channel.server_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Server",
        Request::new(req("stressed")),
    );
    assert_eq!(
        ran.load(Ordering::SeqCst),
        2,
        "server-streaming interceptor must run when the method returns"
    );
    drop(streaming);

    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        3,
        "client-streaming interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    assert_eq!(
        ran.load(Ordering::SeqCst),
        4,
        "bidi interceptor must run when the method returns"
    );
    drop(call);
    drop(tx);
}

#[tokio::test]
async fn a_tls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_ca();
    let client = intercept_counts_create(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create(&client, &ran);
}

#[tokio::test]
async fn an_mtls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_mtls();
    let client = intercept_counts_create(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create(&client, &ran);
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_runs_when_the_call_is_created() {
    let (path, _guard) = unix_test_path();
    let ran = Arc::new(AtomicUsize::new(0));
    let client = intercept_counts_create(Channel::connect_unix_lazy(&path).expect("lazy"), &ran);
    assert_interceptors_run_on_create(&client, &ran);
}

#[tokio::test]
async fn a_from_io_client_interceptor_runs_when_the_call_is_created() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let ran = Arc::new(AtomicUsize::new(0));
    let client = intercept_counts_create(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &ran,
    );
    assert_interceptors_run_on_create(&client, &ran);
    server.abort();
}

#[tokio::test]
async fn test_client_interceptors_run_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client = intercept_counts_create_test(Channel::connect_lazy(addr).expect("lazy"), &ran);
    assert_interceptors_run_on_create_test(&client, &ran);
}

#[tokio::test]
async fn a_test_tls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_ca();
    let client = intercept_counts_create_test(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create_test(&client, &ran);
}

#[tokio::test]
async fn a_test_mtls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_mtls();
    let client = intercept_counts_create_test(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create_test(&client, &ran);
}

#[cfg(unix)]
#[tokio::test]
async fn a_test_unix_client_interceptor_runs_when_the_call_is_created() {
    let (path, _guard) = unix_test_path();
    let ran = Arc::new(AtomicUsize::new(0));
    let client =
        intercept_counts_create_test(Channel::connect_unix_lazy(&path).expect("lazy"), &ran);
    assert_interceptors_run_on_create_test(&client, &ran);
}

#[tokio::test]
async fn a_test_from_io_client_interceptor_runs_when_the_call_is_created() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    let ran = Arc::new(AtomicUsize::new(0));
    let client = intercept_counts_create_test(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &ran,
    );
    assert_interceptors_run_on_create_test(&client, &ran);
    server.abort();
}

#[tokio::test]
async fn reverser_client_interceptors_run_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let channel = intercept_counts_create_channel(Channel::connect_lazy(addr).expect("lazy"), &ran);
    assert_interceptors_run_on_create_channel(&channel, &ran);
}

#[tokio::test]
async fn a_reverser_tls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_ca();
    let channel = intercept_counts_create_channel(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create_channel(&channel, &ran);
}

#[tokio::test]
async fn a_reverser_mtls_client_interceptor_runs_when_the_call_is_created() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let ran = Arc::new(AtomicUsize::new(0));
    let client_tls = client_mtls();
    let channel = intercept_counts_create_channel(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
        &ran,
    );
    assert_interceptors_run_on_create_channel(&channel, &ran);
}

#[cfg(unix)]
#[tokio::test]
async fn a_reverser_unix_client_interceptor_runs_when_the_call_is_created() {
    let (path, _guard) = unix_test_path();
    let ran = Arc::new(AtomicUsize::new(0));
    let channel =
        intercept_counts_create_channel(Channel::connect_unix_lazy(&path).expect("lazy"), &ran);
    assert_interceptors_run_on_create_channel(&channel, &ran);
}

#[tokio::test]
async fn a_reverser_from_io_client_interceptor_runs_when_the_call_is_created() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).serve_connection(server_io)
    });
    let ran = Arc::new(AtomicUsize::new(0));
    let channel = intercept_counts_create_channel(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &ran,
    );
    assert_interceptors_run_on_create_channel(&channel, &ran);
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_the_method_path() {
    let (addr, listener) = bind().await;
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.metadata().get("x-path") != Some(rpc.path()) {
                    return Err(Status::invalid_argument(format!(
                        "x-path {:?} path {}",
                        rpc.metadata().get("x-path"),
                        rpc.path()
                    )));
                }
                if rpc.metadata().get("x-service") != Some(rpc.service()) {
                    return Err(Status::invalid_argument(format!(
                        "x-service {:?} service {}",
                        rpc.metadata().get("x-service"),
                        rpc.service()
                    )));
                }
                if rpc.metadata().get("x-method") != Some(rpc.method()) {
                    return Err(Status::invalid_argument(format!(
                        "x-method {:?} method {}",
                        rpc.metadata().get("x-method"),
                        rpc.method()
                    )));
                }
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });

    let client = GreeterClient::new(channel(addr).await).intercept(|call: &mut Outgoing<'_>| {
        let path = call.path();
        call.metadata_mut().insert("x-path", path)?;
        let service = call.service();
        call.metadata_mut().set("x-service", service)?;
        let method = call.method();
        call.metadata_mut().set("x-method", method)?;
        Ok(())
    });
    echo_every_shape(&client, None).await;

    task.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_every_shape_context() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_context)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await).intercept(stamp_outgoing_context);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[test]
fn endpoint_setters_reach_its_configuration() {
    let config = pbrs_grpc::Endpoint::from_static("http://greeter.internal")
        .expect("endpoint")
        .max_frame_size(1 << 16)
        .header_table_size(8192)
        .max_concurrent_reset_streams(7)
        .reset_stream_duration(Duration::from_secs(3))
        .max_local_error_reset_streams(9)
        .max_send_buffer_size(1 << 17)
        .send_compressed(true)
        .config();
    assert_eq!(config.frame_size(), 1 << 16);
    assert_eq!(config.header_table(), 8192);
    assert_eq!(config.concurrent_reset_streams(), 7);
    assert_eq!(config.reset_stream_ttl(), Duration::from_secs(3));
    assert_eq!(config.local_error_reset_streams(), 9);
    assert_eq!(config.send_buffer_size(), 1 << 17);
    assert!(config.compresses_outbound());
}
