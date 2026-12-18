use super::*;

#[tokio::test]
async fn test_service_interceptor_rejects_with_from_error_details() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked_from_error_details()))
            .serve_listener(listener)
    })
    .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_client_interceptor_rejects_with_typed_status() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await)
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_client_interceptor_rejects_with_from_error_details() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await)
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked_from_error_details()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_client_interceptor_sees_every_shape_context() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_context)
            .serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await).intercept(stamp_outgoing_context);
    echo_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_send_compressed_gzips_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_listener(listener)
    })
    .await;
    let client = TestServiceClient::new(channel(addr).await.send_compressed());
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_send_compressed_gzips_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = TestServiceClient::new(tls_channel(addr).await.send_compressed());
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_send_compressed_gzips_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = TestServiceClient::new(tls_channel_with(addr, client_tls).await.send_compressed());
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_interceptor_rejects_with_typed_status() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_client_interceptor_rejects_with_typed_status() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client = TestServiceClient::new(tls_channel(addr).await)
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_client_interceptor_sees_every_shape_context() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_context)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = TestServiceClient::new(tls_channel(addr).await).intercept(stamp_outgoing_context);
    echo_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_interceptor_rejects_with_typed_status() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_test_blocked_every_shape(&TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_client_interceptor_rejects_with_typed_status() {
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
    let client = TestServiceClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_client_interceptor_sees_every_shape_context() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_context)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = TestServiceClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(stamp_outgoing_context);
    echo_test_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_send_compressed_gzips_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::connect_unix(&path)
            .await
            .expect("connect")
            .send_compressed(),
    );
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_test_blocked_every_shape(&TestServiceClient::new(
        Channel::connect_unix(&path).await.expect("connect"),
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_client_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = TestServiceClient::new(Channel::connect_unix(&path).await.expect("connect"))
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_client_interceptor_sees_every_shape_context() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_context)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = TestServiceClient::new(Channel::connect_unix(&path).await.expect("connect"))
        .intercept(stamp_outgoing_context);
    echo_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_send_compressed_gzips_every_shape() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .send_compressed()
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    );
    gzip_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_interceptor_rejects_with_typed_status() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_client_interceptor_rejects_with_typed_status() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_client_interceptor_sees_every_shape_context() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .intercept(require_stamped_context)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(stamp_outgoing_context);
    echo_test_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_handlers_return_typed_status_on_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| TestServiceServer::new(FailTestService).serve_listener(listener))
            .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_handlers_return_from_error_details_on_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(FailTestServiceFromErrorDetails).serve_listener(listener)
    })
    .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_handlers_return_typed_status_on_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(FailTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_handlers_return_typed_status_on_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(FailTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_test_blocked_every_shape(&TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_handlers_return_typed_status_on_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        TestServiceServer::new(FailTestService)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_test_blocked_every_shape(&TestServiceClient::new(
        Channel::connect_unix(&path).await.expect("connect"),
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_handlers_return_typed_status_on_every_shape() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(FailTestService)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_test_blocked_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn test_service_typed_google_rpc_status_after_a_streamed_message() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(TypedAfterHeadersTest).serve_listener(listener)
    })
    .await;
    assert_test_typed_status_after_streamed_message(&TestServiceClient::new(channel(addr).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_error_details_after_a_streamed_message() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(TypedAfterHeadersTestFromErrorDetails).serve_listener(listener)
    })
    .await;
    assert_test_typed_status_after_streamed_message(&TestServiceClient::new(channel(addr).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(TypedAfterHeadersTest).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_test_typed_status_after_streamed_message(&TestServiceClient::new(
        tls_channel(addr).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(TypedAfterHeadersTest).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_test_typed_status_after_streamed_message(&TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_typed_google_rpc_status_after_a_streamed_message() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(TypedAfterHeadersTest).serve_unix(sock));
    assert_test_typed_status_after_streamed_message(&TestServiceClient::new(
        unix_channel(&path).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_typed_google_rpc_status_after_a_streamed_message() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        TestServiceServer::new(TypedAfterHeadersTest)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_test_typed_status_after_streamed_message(&client).await;
    task.abort();
}

struct FailTestService;

impl TestService for FailTestService {
    async fn empty_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(interceptor_blocked())
    }

    async fn unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(interceptor_blocked())
    }

    async fn cacheable_unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(interceptor_blocked())
    }

    async fn streaming_output_call(
        &self,
        _: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked())
    }

    async fn streaming_input_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        Err(interceptor_blocked())
    }

    async fn full_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked())
    }

    async fn half_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked())
    }

    async fn unimplemented_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(interceptor_blocked())
    }
}

struct FailTestServiceFromErrorDetails;

impl TestService for FailTestServiceFromErrorDetails {
    async fn empty_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn cacheable_unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn streaming_output_call(
        &self,
        _: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn streaming_input_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn full_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn half_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(interceptor_blocked_from_error_details())
    }

    async fn unimplemented_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(interceptor_blocked_from_error_details())
    }
}

fn fail_test_after_one() -> pbrs_grpc::Streaming<StreamingOutputCallResponse> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        let mut reply = StreamingOutputCallResponse::new();
        let mut payload = Payload::new();
        payload.set_body(b"ada".to_vec());
        reply.set_payload(payload);
        tx.send(reply).await.ok();
        tx.fail(typed_after_headers_status()).await;
    }));
    stream
}

fn fail_test_after_one_from_error_details() -> pbrs_grpc::Streaming<StreamingOutputCallResponse> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        let mut reply = StreamingOutputCallResponse::new();
        let mut payload = Payload::new();
        payload.set_body(b"ada".to_vec());
        reply.set_payload(payload);
        tx.send(reply).await.ok();
        tx.fail(typed_after_headers_from_error_details()).await;
    }));
    stream
}

/// Server-streaming and bidi only: EmptyCall / StreamingInputCall have no
/// response DATA then trailers.
struct TypedAfterHeadersTest;

impl TestService for TypedAfterHeadersTest {
    async fn empty_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn cacheable_unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn streaming_output_call(
        &self,
        _: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Ok(Response::new(fail_test_after_one()))
    }

    async fn streaming_input_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn full_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Ok(Response::new(fail_test_after_one()))
    }

    async fn half_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn unimplemented_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }
}

struct TypedAfterHeadersTestFromErrorDetails;

impl TestService for TypedAfterHeadersTestFromErrorDetails {
    async fn empty_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn cacheable_unary_call(
        &self,
        _: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn streaming_output_call(
        &self,
        _: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Ok(Response::new(fail_test_after_one_from_error_details()))
    }

    async fn streaming_input_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn full_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Ok(Response::new(fail_test_after_one_from_error_details()))
    }

    async fn half_duplex_call(
        &self,
        _: Request<pbrs_grpc::Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<StreamingOutputCallResponse>>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }

    async fn unimplemented_call(&self, _: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(Status::unimplemented("typed-after-headers"))
    }
}

async fn assert_test_typed_status_after_streamed_message(client: &TestServiceClient) {
    let mut stream = client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(first.payload().body(), b"ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let mut stream = client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(first.payload().body(), b"ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));

    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(first.payload().body(), b"ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(first.payload().body(), b"ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));
}
