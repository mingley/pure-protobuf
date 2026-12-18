use super::*;

fn mismatched_packed_status() -> Status {
    let info = pbrs_grpc::pb::ErrorInfo::with_reason("MISSING", "example.com");
    let packed = Status::with_error_details(
        Code::NotFound,
        "gone",
        [pbrs_grpc::Any::pack(&info).expect("pack")],
    )
    .expect("encode");
    let mut status = Status::permission_denied("no");
    status.set_details(packed.details().to_vec());
    status
}

fn assert_ascii_wins_over_mismatched_packed(err: &Status) {
    assert_eq!(err.code(), Code::PermissionDenied, "{err}");
    assert_eq!(err.message(), "no");
    assert_eq!(err.details(), mismatched_packed_status().details());
    assert_eq!(
        err.rpc().expect_err("conflicting code").code(),
        Code::Internal
    );
    assert_eq!(
        err.error_details().expect_err("conflicting code").code(),
        Code::Internal
    );
    assert!(err.error_info().is_none());
}

async fn assert_ascii_wins_mismatched_packed_every_shape(client: &GreeterClient) {
    assert_ascii_wins_over_mismatched_packed(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    match client.server_hello(Request::new(req("ada"))).await {
        Err(err) => assert_ascii_wins_over_mismatched_packed(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_ascii_wins_over_mismatched_packed(&err),
            Ok(_) => panic!("server-stream mismatched packed must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    assert_ascii_wins_over_mismatched_packed(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_ascii_wins_over_mismatched_packed(&call.await.expect_err("bidi"));
    drop(tx);
}

struct MismatchGreeter;

impl Greeter for MismatchGreeter {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(mismatched_packed_status())
    }

    async fn client_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(mismatched_packed_status())
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(mismatched_packed_status())
    }

    async fn stream_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(mismatched_packed_status())
    }
}

fn rich_fail() -> Status {
    let mut status = Status::failed_precondition("quota");
    status.set_details(vec![0x08, 0x09]);
    status
        .metadata_mut()
        .insert("x-retry-after", "30")
        .expect("md");
    status
}

fn assert_rich_fail(err: &Status) {
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    assert_eq!(err.message(), "quota");
    assert_eq!(err.details(), &[0x08, 0x09]);
    assert_eq!(err.metadata().get("x-retry-after"), Some("30"));
    assert!(err.metadata().get_bin("grpc-status-details-bin").is_none());
}

async fn assert_raw_status_details_every_shape(client: &GreeterClient) {
    assert_rich_fail(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    match client.server_hello(Request::new(req("ada"))).await {
        Err(err) => assert_rich_fail(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_rich_fail(&err),
            Ok(_) => panic!("server-stream raw details must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    assert_rich_fail(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_rich_fail(&call.await.expect_err("bidi"));
    drop(tx);
}

struct RichFail;

impl Greeter for RichFail {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(rich_fail())
    }

    async fn client_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(rich_fail())
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(rich_fail())
    }

    async fn stream_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(rich_fail())
    }
}

async fn queued_fail_after_one() -> pbrs_grpc::Streaming<HelloReply> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(2);
    let mut reply = HelloReply::new();
    reply.set_message("ada");
    tx.send(reply).await.expect("queue valid reply");
    tx.fail(typed_after_headers_status()).await;
    stream
}

struct QueuedFailure;

impl Greeter for QueuedFailure {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("queued-failure"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("queued-failure"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(queued_fail_after_one().await))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(queued_fail_after_one().await))
    }
}

/// Server-streaming and bidi only: unary and client-streaming have no
/// response DATA then trailers.
struct TypedAfterHeaders;

impl Greeter for TypedAfterHeaders {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(fail_after_one()))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(fail_after_one()))
    }
}

struct TypedAfterHeadersFromErrorDetails;

impl Greeter for TypedAfterHeadersFromErrorDetails {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(fail_after_one_from_error_details()))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(Response::new(fail_after_one_from_error_details()))
    }
}

async fn assert_typed_status_after_streamed_message(client: &GreeterClient) {
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));
}

#[tokio::test]
async fn from_error_details_after_a_streamed_message() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TypedAfterHeadersFromErrorDetails).serve_listener(listener)
    })
    .await;
    assert_typed_status_after_streamed_message(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn queued_response_is_delivered_before_producer_error_trailers() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(QueuedFailure).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await);
    for shape in ["server", "bidi"] {
        let mut stream = if shape == "server" {
            client
                .server_hello(Request::new(req("ada")))
                .await
                .expect("server-stream headers")
                .into_inner()
        } else {
            let (tx, call) = client.stream_hello(Request::new(()));
            tx.close();
            call.await.expect("bidi headers").into_inner()
        };
        let first = tokio::time::timeout(Duration::from_secs(3), stream.message())
            .await
            .expect("first response stalled")
            .expect("first response status")
            .expect("first response message");
        assert_eq!(name_of(&first), "ada", "{shape}");
        let status = tokio::time::timeout(Duration::from_secs(3), stream.message())
            .await
            .expect("error trailers stalled")
            .expect_err("producer error must not become OK");
        assert_typed_after_headers(&status);
    }
    task.abort();
}

#[tokio::test]
async fn a_client_interceptor_can_reject_with_typed_status_details() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let client = GreeterClient::new(Channel::connect_lazy(addr).expect("lazy"))
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));

    assert_interceptor_blocked(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    assert_interceptor_blocked(
        &client
            .server_hello(Request::new(req("ada")))
            .await
            .expect_err("server-stream"),
    );
    let (tx, call) = client.client_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

#[tokio::test]
async fn a_client_interceptor_can_reject_with_from_error_details() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let client = GreeterClient::new(Channel::connect_lazy(addr).expect("lazy"))
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked_from_error_details()));

    assert_interceptor_blocked(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    assert_interceptor_blocked(
        &client
            .server_hello(Request::new(req("ada")))
            .await
            .expect_err("server-stream"),
    );
    let (tx, call) = client.client_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

#[tokio::test]
async fn a_server_interceptor_can_reject_with_from_error_details() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(|_: &mut Rpc| Err(interceptor_api_disabled_from_error_details()))
            .serve_listener(listener)
    })
    .await;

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

fn interceptor_api_disabled_from_error_details() -> Status {
    let details = pbrs_grpc::pb::ErrorDetails {
        error_info: Some(pbrs_grpc::pb::ErrorInfo::with_reason(
            "API_DISABLED",
            "example.com",
        )),
        ..pbrs_grpc::pb::ErrorDetails::default()
    };
    Status::from_error_details(Code::FailedPrecondition, "api disabled", &details).expect("details")
}

fn quota_with_retry() -> Status {
    let details = pbrs_grpc::pb::ErrorDetails {
        retry_info: Some(pbrs_grpc::pb::RetryInfo::with_retry_delay(
            Duration::from_millis(1500),
        )),
        ..pbrs_grpc::pb::ErrorDetails::default()
    };
    Status::from_error_details(Code::ResourceExhausted, "quota", &details).expect("details")
}

fn assert_quota_retry(err: &Status) {
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    assert_eq!(err.message(), "quota");
    assert!(
        !err.is_retryable(),
        "RESOURCE_EXHAUSTED must not be A6-retryable: {err}"
    );
    assert_eq!(err.retry_delay(), Some(Duration::from_millis(1500)));
}

async fn assert_retry_hint_every_shape(client: &GreeterClient) {
    assert_quota_retry(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    match client.server_hello(Request::new(req("ada"))).await {
        Err(err) => assert_quota_retry(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_quota_retry(&err),
            Ok(_) => panic!("server-stream retry-hint must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    assert_quota_retry(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_quota_retry(&call.await.expect_err("bidi"));
    drop(tx);
}

struct RetryHint;

impl Greeter for RetryHint {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(quota_with_retry())
    }

    async fn client_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(quota_with_retry())
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(quota_with_retry())
    }

    async fn stream_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(quota_with_retry())
    }
}

#[tokio::test]
async fn retry_info_is_status_retry_delay_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(RetryHint).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await);
    assert_retry_hint_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn from_io_retry_info_is_status_retry_delay() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(RetryHint).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_retry_hint_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn tls_handlers_return_typed_status_on_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(FailGreeter).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_greeter_blocked_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_handlers_return_typed_status_on_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(FailGreeter).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_greeter_blocked_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_handlers_return_typed_status_on_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(FailGreeter)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_greeter_blocked_every_shape(&GreeterClient::new(
        Channel::connect_unix(&path).await.expect("connect"),
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_handlers_return_typed_status_on_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(FailGreeter).serve_connection(server_io));
    assert_greeter_blocked_every_shape(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;

    server.abort();
}

#[tokio::test]
async fn ascii_wins_over_mismatched_packed_on_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(MismatchGreeter).serve_listener(listener))
            .await;
    assert_ascii_wins_mismatched_packed_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_ascii_wins_over_mismatched_packed_on_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(MismatchGreeter).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_ascii_wins_mismatched_packed_every_shape(&GreeterClient::new(tls_channel(addr).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn mtls_ascii_wins_over_mismatched_packed_on_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(MismatchGreeter).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_ascii_wins_mismatched_packed_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_ascii_wins_over_mismatched_packed_on_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(MismatchGreeter)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_ascii_wins_mismatched_packed_every_shape(&GreeterClient::new(
        Channel::connect_unix(&path).await.expect("connect"),
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_ascii_wins_over_mismatched_packed_on_every_shape() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(MismatchGreeter).serve_connection(server_io)
    });
    assert_ascii_wins_mismatched_packed_every_shape(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn tls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TypedAfterHeaders).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_typed_status_after_streamed_message(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TypedAfterHeaders).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_typed_status_after_streamed_message(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_typed_google_rpc_status_after_a_streamed_message() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(TypedAfterHeaders).serve_unix(sock));
    assert_typed_status_after_streamed_message(&GreeterClient::new(unix_channel(&path).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_typed_google_rpc_status_after_a_streamed_message() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(TypedAfterHeaders).serve_connection(server_io)
    });
    assert_typed_status_after_streamed_message(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn tls_raw_status_details_round_trip() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(RichFail).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_raw_status_details_every_shape(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_raw_status_details_round_trip() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(RichFail).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_raw_status_details_every_shape(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_raw_status_details_round_trip() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(RichFail).serve_unix(sock));
    assert_raw_status_details_every_shape(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_raw_status_details_round_trip() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(RichFail).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_raw_status_details_every_shape(&GreeterClient::new(channel)).await;
    server.abort();
}
