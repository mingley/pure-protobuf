use super::*;

#[tokio::test]
async fn a_client_interceptor_rejects_reverser_with_from_error_details() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });

    let ch = channel(addr)
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked_from_error_details()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);

    task.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_reverser_context() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_context);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });

    echo_reverser_every_shape(&channel(addr).await.intercept(stamp_outgoing_context)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);

    task.abort();
}

#[tokio::test]
async fn reverser_send_compressed_gzips_every_shape() {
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
    gzip_reverser_every_shape(&channel(addr).await.send_compressed()).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_tls_send_compressed_gzips_every_shape() {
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
    gzip_reverser_every_shape(&tls_channel(addr).await.send_compressed()).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_send_compressed_gzips_every_shape() {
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
    gzip_reverser_every_shape(&tls_channel_with(addr, client_tls).await.send_compressed()).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_tls_interceptor_rejects_with_typed_status() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service =
        Reverser::new(Arc::clone(&seen)).intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_reverser_blocked_every_shape(&tls_channel(addr).await).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_tls_client_interceptor_rejects_with_typed_status() {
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
    let ch = tls_channel(addr)
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_tls_client_interceptor_sees_every_shape_context() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_context);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    echo_reverser_every_shape(&tls_channel(addr).await.intercept(stamp_outgoing_context)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_interceptor_rejects_with_typed_status() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service =
        Reverser::new(Arc::clone(&seen)).intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_reverser_blocked_every_shape(&tls_channel_with(addr, client_tls).await).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_client_interceptor_rejects_with_typed_status() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let ch = tls_channel_with(addr, client_tls)
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_client_interceptor_sees_every_shape_context() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_stamped_context);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    echo_reverser_every_shape(
        &tls_channel_with(addr, client_tls)
            .await
            .intercept(stamp_outgoing_context),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_send_compressed_gzips_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .send_compressed()
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    gzip_reverser_every_shape(
        &Channel::connect_unix(&path)
            .await
            .expect("connect")
            .send_compressed(),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let seen = Arc::new(AtomicUsize::new(0));
    let service =
        Reverser::new(Arc::clone(&seen)).intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_reverser_blocked_every_shape(&Channel::connect_unix(&path).await.expect("connect"))
        .await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_client_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let ch = Channel::connect_unix(&path)
        .await
        .expect("connect")
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_client_interceptor_sees_every_shape_context() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_context);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    echo_reverser_every_shape(
        &Channel::connect_unix(&path)
            .await
            .expect("connect")
            .intercept(stamp_outgoing_context),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_send_compressed_gzips_every_shape() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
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
            .send_compressed(),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_interceptor_rejects_with_typed_status() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service =
        Reverser::new(Arc::clone(&seen)).intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()));
    let task = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    assert_reverser_blocked_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_client_interceptor_rejects_with_typed_status() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io")
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_client_interceptor_sees_every_shape_context() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_stamped_context);
    let task = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    echo_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .intercept(stamp_outgoing_context),
    )
    .await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
    task.abort();
}

#[tokio::test]
async fn reverser_handlers_return_typed_status_on_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| Server::new(FailReverser).serve_listener(listener)).await;
    assert_reverser_blocked_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_handlers_return_from_error_details_on_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(FailReverserFromErrorDetails).serve_listener(listener)
    })
    .await;
    assert_reverser_blocked_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_tls_handlers_return_typed_status_on_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(FailReverser).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_reverser_blocked_every_shape(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_handlers_return_typed_status_on_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(FailReverser).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_blocked_every_shape(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_handlers_return_typed_status_on_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        Server::new(FailReverser)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_reverser_blocked_every_shape(&Channel::connect_unix(&path).await.expect("connect"))
        .await;
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_handlers_return_typed_status_on_every_shape() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        Server::new(FailReverser)
            .serve_connection(server_io)
            .await
            .ok();
    });
    assert_reverser_blocked_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn reverser_typed_google_rpc_status_after_a_streamed_message() {
    let (addr, task) =
        start_tcp(move |listener| Server::new(TypedAfterHeadersReverser).serve_listener(listener))
            .await;
    assert_reverser_typed_status_after_streamed_message(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_from_error_details_after_a_streamed_message() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TypedAfterHeadersReverserFromErrorDetails).serve_listener(listener)
    })
    .await;
    assert_reverser_typed_status_after_streamed_message(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_tls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TypedAfterHeadersReverser).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_reverser_typed_status_after_streamed_message(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn reverser_mtls_typed_google_rpc_status_after_a_streamed_message() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TypedAfterHeadersReverser).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_typed_status_after_streamed_message(&tls_channel_with(addr, client_tls).await)
        .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn reverser_unix_typed_google_rpc_status_after_a_streamed_message() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        Server::new(TypedAfterHeadersReverser)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    assert_reverser_typed_status_after_streamed_message(
        &Channel::connect_unix(&path).await.expect("connect"),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn reverser_from_io_typed_google_rpc_status_after_a_streamed_message() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        Server::new(TypedAfterHeadersReverser)
            .serve_connection(server_io)
            .await
            .ok();
    });
    assert_reverser_typed_status_after_streamed_message(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    task.abort();
}

struct FailReverser;

impl Service for FailReverser {
    const NAME: &'static str = "demo.Reverser";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Reverse" => {
                rpc.unary(|_: Request<HelloRequest>| async {
                    Err::<Response<HelloReply>, _>(interceptor_blocked())
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(|_: Request<HelloRequest>| async {
                    Err::<Response<pbrs_grpc::Streaming<HelloReply>>, _>(interceptor_blocked())
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<HelloReply>, _>(interceptor_blocked())
                })
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<pbrs_grpc::Streaming<HelloReply>>, _>(interceptor_blocked())
                })
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

struct FailReverserFromErrorDetails;

impl Service for FailReverserFromErrorDetails {
    const NAME: &'static str = "demo.Reverser";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Reverse" => {
                rpc.unary(|_: Request<HelloRequest>| async {
                    Err::<Response<HelloReply>, _>(interceptor_blocked_from_error_details())
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(|_: Request<HelloRequest>| async {
                    Err::<Response<pbrs_grpc::Streaming<HelloReply>>, _>(
                        interceptor_blocked_from_error_details(),
                    )
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<HelloReply>, _>(interceptor_blocked_from_error_details())
                })
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<pbrs_grpc::Streaming<HelloReply>>, _>(
                        interceptor_blocked_from_error_details(),
                    )
                })
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

/// Server-streaming and bidi only: unary and client-streaming have no
/// response DATA then trailers.
struct TypedAfterHeadersReverser;

impl Service for TypedAfterHeadersReverser {
    const NAME: &'static str = "demo.Reverser";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Reverse" => {
                rpc.unary(|_: Request<HelloRequest>| async {
                    Err::<Response<HelloReply>, _>(Status::unimplemented("typed-after-headers"))
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(|_: Request<HelloRequest>| async {
                    Ok::<Response<pbrs_grpc::Streaming<HelloReply>>, Status>(Response::new(
                        fail_after_one(),
                    ))
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<HelloReply>, _>(Status::unimplemented("typed-after-headers"))
                })
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Ok::<Response<pbrs_grpc::Streaming<HelloReply>>, Status>(Response::new(
                        fail_after_one(),
                    ))
                })
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

struct TypedAfterHeadersReverserFromErrorDetails;

impl Service for TypedAfterHeadersReverserFromErrorDetails {
    const NAME: &'static str = "demo.Reverser";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Reverse" => {
                rpc.unary(|_: Request<HelloRequest>| async {
                    Err::<Response<HelloReply>, _>(Status::unimplemented("typed-after-headers"))
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(|_: Request<HelloRequest>| async {
                    Ok::<Response<pbrs_grpc::Streaming<HelloReply>>, Status>(Response::new(
                        fail_after_one_from_error_details(),
                    ))
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Err::<Response<HelloReply>, _>(Status::unimplemented("typed-after-headers"))
                })
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(|_: Request<pbrs_grpc::Streaming<HelloRequest>>| async {
                    Ok::<Response<pbrs_grpc::Streaming<HelloReply>>, Status>(Response::new(
                        fail_after_one_from_error_details(),
                    ))
                })
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

async fn assert_reverser_typed_status_after_streamed_message(channel: &Channel) {
    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("ada")),
        )
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("ada")),
        )
        .await
        .expect("headers")
        .into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.message().await.expect_err("status"));

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&first), "ada");
    assert_typed_after_headers(&stream.trailers().await.expect_err("trailers"));
}
