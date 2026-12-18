use super::*;

/// The wrapping-service pattern from `docs/grpc.md`: authenticate, then
/// delegate. `NAME` and `ALIASES` are inherited, so the wrapper mounts where
/// the wrapped service would, including a reflection v1alpha path alias.
struct RequireAuth<S> {
    inner: Arc<S>,
    token: String,
}

impl<S: Service> Service for RequireAuth<S> {
    const NAME: &'static str = S::NAME;
    const ALIASES: &'static [&'static str] = S::ALIASES;

    async fn call(&self, rpc: Rpc) {
        if rpc.metadata().get("authorization") != Some(self.token.as_str()) {
            return rpc.reject(Status::unauthenticated("bad or missing token"));
        }
        self.inner.call(rpc).await;
    }
}

#[tokio::test]
async fn a_wrapping_service_can_reject_before_the_body_is_read() {
    let (addr, listener) = bind().await;
    let guard = RequireAuth {
        inner: Arc::new(GreeterServer::new(Echo)),
        token: "Bearer letmein".to_owned(),
    };
    let task = tokio::spawn(async move {
        Server::new(guard).serve_listener(listener).await.ok();
    });

    let client = GreeterClient::new(channel(addr).await);

    assert_err_on_every_shape(&client, Code::Unauthenticated).await;

    let allowed = GreeterClient::new(channel(addr).await).intercept(inject_bearer);
    echo_every_shape(&allowed, None).await;

    task.abort();
}

#[tokio::test]
async fn a_tls_wrapping_service_can_reject_before_the_body_is_read() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let guard = RequireAuth {
        inner: Arc::new(GreeterServer::new(Echo)),
        token: "Bearer letmein".to_owned(),
    };
    let task = tokio::spawn(async move {
        Server::new(guard)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_err_on_every_shape(
        &GreeterClient::new(tls_channel(addr).await),
        Code::Unauthenticated,
    )
    .await;
    let allowed = GreeterClient::new(tls_channel(addr).await).intercept(inject_bearer);
    echo_every_shape(&allowed, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_wrapping_service_can_reject_before_the_body_is_read() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let guard = RequireAuth {
        inner: Arc::new(GreeterServer::new(Echo)),
        token: "Bearer letmein".to_owned(),
    };
    let task = tokio::spawn(async move {
        Server::new(guard)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_err_on_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        Code::Unauthenticated,
    )
    .await;
    let allowed =
        GreeterClient::new(tls_channel_with(addr, client_tls).await).intercept(inject_bearer);
    echo_every_shape(&allowed, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_wrapping_service_can_reject_before_the_body_is_read() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let task = tokio::spawn(async move {
        Server::new(RequireAuth {
            inner: Arc::new(GreeterServer::new(Echo)),
            token: "Bearer letmein".to_owned(),
        })
        .serve_unix(sock)
        .await
        .ok();
    });
    assert_err_on_every_shape(
        &GreeterClient::new(unix_channel(&path).await),
        Code::Unauthenticated,
    )
    .await;
    let allowed = GreeterClient::new(unix_channel(&path).await).intercept(inject_bearer);
    echo_every_shape(&allowed, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_wrapping_service_can_reject_before_the_body_is_read() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        Server::new(RequireAuth {
            inner: Arc::new(GreeterServer::new(Echo)),
            token: "Bearer letmein".to_owned(),
        })
        .serve_connection(server_io)
        .await
        .ok();
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_err_on_every_shape(&GreeterClient::new(ch.clone()), Code::Unauthenticated).await;
    echo_every_shape(&GreeterClient::new(ch).intercept(inject_bearer), None).await;
    server.abort();
}

fn require_bearer(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.metadata().get("authorization") != Some("Bearer letmein") {
        return Err(Status::unauthenticated("bad or missing token"));
    }
    Ok(())
}

fn inject_bearer(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.metadata_mut()
        .insert("authorization", "Bearer letmein")?;
    Ok(())
}

fn interceptor_require_trace(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.metadata().get("x-trace").is_none() {
        return Err(Status::invalid_argument("missing x-trace"));
    }
    Ok(())
}

fn interceptor_inject_trace_and_bearer(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.metadata_mut().insert("x-trace", "1")?;
    call.metadata_mut()
        .insert("authorization", "Bearer letmein")?;
    Ok(())
}

fn only_auth<T>(mut request: Request<T>) -> Request<T> {
    request
        .metadata_mut()
        .insert("authorization", "Bearer letmein")
        .expect("metadata");
    request
}

async fn assert_stack_rejects_auth_without_trace(client: &GreeterClient) {
    assert_err_on_every_shape(client, Code::InvalidArgument).await;
    let err = client
        .say_hello(only_auth(Request::new(req("ada"))))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let err = client
        .server_hello(only_auth(Request::new(req("ada"))))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let (tx, call) = client.client_hello(only_auth(Request::new(())));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    drop(tx);
    let (tx, call) = client.stream_hello(only_auth(Request::new(())));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    drop(tx);
}

async fn assert_add_service_bearer(
    denied_g: &GreeterClient,
    denied_t: &TestServiceClient,
    allowed_g: &GreeterClient,
    allowed_t: &TestServiceClient,
) {
    assert_err_on_every_shape(denied_g, Code::Unauthenticated).await;
    assert_err_on_test_every_shape(denied_t, Code::Unauthenticated).await;
    echo_every_shape(allowed_g, None).await;
    echo_test_every_shape(allowed_t).await;
}

#[tokio::test]
async fn h2c_requests_use_the_http_scheme() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                let n = match rpc.scheme() {
                    Some("http") => 1,
                    Some("https") => 2,
                    _ => 3,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });

    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn tcp_rpcs_expose_local_and_remote_addr() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&seen);
    let listen = addr;
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                let n = match (
                    rpc.local_addr(),
                    rpc.remote_addr(),
                    rpc.peer_identity(),
                    rpc.peer_cred(),
                ) {
                    (Some(local), Some(remote), None, None)
                        if local == listen && remote.ip().is_loopback() =>
                    {
                        1
                    }
                    _ => 2,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });

    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn a_generated_handler_sees_authority_scheme_and_parts() {
    struct SeesHttp;

    impl Greeter for SeesHttp {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let msg = sees_http(request)?;
            Ok(Response::new(common::reply(common::name_of_request(&msg))))
        }

        async fn client_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            let _ = sees_http(request)?;
            Ok(Response::new(common::reply("ada")))
        }

        async fn server_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let msg = sees_http(request)?;
            Ok(echo_named_stream(common::name_of_request(&msg)))
        }

        async fn stream_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let _ = sees_http(request)?;
            Ok(echo_named_stream("ada".into()))
        }
    }

    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(SeesHttp).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

async fn assert_generated_intercept(ch: Channel) {
    assert_err_on_every_shape(&GreeterClient::new(ch.clone()), Code::Unauthenticated).await;
    echo_every_shape(&GreeterClient::new(ch).intercept(inject_bearer), None).await;
}

#[tokio::test]
async fn a_generated_server_interceptor_rejects_before_the_handler() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .serve_listener(listener)
    })
    .await;
    assert_generated_intercept(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_generated_server_interceptor_rejects_before_the_handler() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_generated_intercept(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_generated_server_interceptor_rejects_before_the_handler() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_generated_intercept(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_generated_server_interceptor_rejects_before_the_handler() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .serve_unix(sock)
    });
    assert_generated_intercept(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_generated_server_interceptor_rejects_before_the_handler() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .serve_connection(server_io)
    });
    assert_generated_intercept(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn generated_server_interceptors_stack_in_declaration_order() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_listener(listener)
    })
    .await;
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(channel(addr).await)).await;
    echo_every_shape(
        &GreeterClient::new(channel(addr).await).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_generated_server_interceptors_stack_in_declaration_order() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(tls_channel(addr).await)).await;
    echo_every_shape(
        &GreeterClient::new(tls_channel(addr).await).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_generated_server_interceptors_stack_in_declaration_order() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(
        tls_channel_with(addr, client_tls.clone()).await,
    ))
    .await;
    echo_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls).await)
            .intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_generated_server_interceptors_stack_in_declaration_order() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_unix(sock)
    });
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(unix_channel(&path).await)).await;
    echo_every_shape(
        &GreeterClient::new(unix_channel(&path).await)
            .intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_generated_server_interceptors_stack_in_declaration_order() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(ch.clone())).await;
    echo_every_shape(
        &GreeterClient::new(ch).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn intercept_on_a_generated_server_survives_add_service() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_listener(listener)
    })
    .await;
    assert_add_service_bearer(
        &GreeterClient::new(channel(addr).await),
        &TestServiceClient::new(channel(addr).await),
        &GreeterClient::new(channel(addr).await).intercept(inject_bearer),
        &TestServiceClient::new(channel(addr).await).intercept(inject_bearer),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_intercept_on_a_generated_server_survives_add_service() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_add_service_bearer(
        &GreeterClient::new(tls_channel(addr).await),
        &TestServiceClient::new(tls_channel(addr).await),
        &GreeterClient::new(tls_channel(addr).await).intercept(inject_bearer),
        &TestServiceClient::new(tls_channel(addr).await).intercept(inject_bearer),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_intercept_on_a_generated_server_survives_add_service() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_add_service_bearer(
        &GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        &TestServiceClient::new(tls_channel_with(addr, client_tls.clone()).await),
        &GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await)
            .intercept(inject_bearer),
        &TestServiceClient::new(tls_channel_with(addr, client_tls).await).intercept(inject_bearer),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_intercept_on_a_generated_server_survives_add_service() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_unix(sock)
    });
    assert_add_service_bearer(
        &GreeterClient::new(unix_channel(&path).await),
        &TestServiceClient::new(unix_channel(&path).await),
        &GreeterClient::new(unix_channel(&path).await).intercept(inject_bearer),
        &TestServiceClient::new(unix_channel(&path).await).intercept(inject_bearer),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_intercept_on_a_generated_server_survives_add_service() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_bearer)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_add_service_bearer(
        &GreeterClient::new(ch.clone()),
        &TestServiceClient::new(ch.clone()),
        &GreeterClient::new(ch.clone()).intercept(inject_bearer),
        &TestServiceClient::new(ch).intercept(inject_bearer),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn test_service_interceptor_rejects_with_typed_status() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_listener(listener)
    })
    .await;
    assert_test_blocked_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

async fn assert_hand_written_intercept(ch: Channel, seen: &AtomicUsize) {
    assert_reverser_err_every_shape(&ch, Code::Unauthenticated).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    echo_reverser_every_shape(&ch.clone().intercept(inject_bearer)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
}

#[tokio::test]
async fn service_ext_intercept_wraps_a_hand_written_service() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    assert_hand_written_intercept(channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn tls_service_ext_intercept_wraps_a_hand_written_service() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_hand_written_intercept(tls_channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn mtls_service_ext_intercept_wraps_a_hand_written_service() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_hand_written_intercept(tls_channel_with(addr, client_tls).await, &seen).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_service_ext_intercept_wraps_a_hand_written_service() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    assert_hand_written_intercept(unix_channel(&path).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn from_io_service_ext_intercept_wraps_a_hand_written_service() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen)).intercept(require_bearer);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    assert_hand_written_intercept(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &seen,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn service_ext_intercept_rejects_with_typed_status() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service =
        Reverser::new(Arc::clone(&seen)).intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });

    assert_reverser_blocked_every_shape(&channel(addr).await).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);

    task.abort();
}

#[tokio::test]
async fn service_ext_intercept_rejects_with_from_error_details() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen))
        .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked_from_error_details()));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });

    assert_reverser_blocked_every_shape(&channel(addr).await).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);

    task.abort();
}

#[tokio::test]
async fn a_client_interceptor_rejects_reverser_with_typed_status() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen));
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });

    let ch = channel(addr)
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_reverser_blocked_every_shape(&ch).await;
    assert_eq!(seen.load(Ordering::Relaxed), 0);

    task.abort();
}

#[tokio::test]
async fn service_ext_interceptors_stack_in_declaration_order() {
    // Same contract as generated_server_interceptors_stack_in_declaration_order,
    // but wrapping the Service itself. Intercepted::intercept is inherent, so
    // svc.intercept(trace).intercept(require_bearer) runs trace first. Onion
    // wrapping would run require_bearer first and return Unauthenticated.
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen))
        .intercept(interceptor_require_trace)
        .intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    });
    assert_service_ext_stack(channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn tls_service_ext_interceptors_stack_in_declaration_order() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen))
        .intercept(interceptor_require_trace)
        .intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_service_ext_stack(tls_channel(addr).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn mtls_service_ext_interceptors_stack_in_declaration_order() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::mtls(
        Arc::clone(&seen),
        client_identity().certificates().next().expect("leaf"),
    )
    .intercept(interceptor_require_trace)
    .intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_service_ext_stack(tls_channel_with(addr, client_tls).await, &seen).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_service_ext_interceptors_stack_in_declaration_order() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen))
        .intercept(interceptor_require_trace)
        .intercept(require_bearer);
    let task = tokio::spawn(async move {
        Server::new(service).serve_unix(sock).await.ok();
    });
    assert_service_ext_stack(unix_channel(&path).await, &seen).await;
    task.abort();
}

#[tokio::test]
async fn from_io_service_ext_interceptors_stack_in_declaration_order() {
    let (client_io, server_io) = duplex_pair();
    let seen = Arc::new(AtomicUsize::new(0));
    let service = Reverser::new(Arc::clone(&seen))
        .intercept(interceptor_require_trace)
        .intercept(require_bearer);
    let server = tokio::spawn(async move {
        Server::new(service).serve_connection(server_io).await.ok();
    });
    assert_service_ext_stack(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
        &seen,
    )
    .await;
    server.abort();
}

async fn assert_service_ext_stack(ch: Channel, seen: &AtomicUsize) {
    assert_reverser_err_every_shape(&ch, Code::InvalidArgument).await;
    assert_reverser_err_every_shape(&ch.clone().intercept(inject_bearer), Code::InvalidArgument)
        .await;
    echo_reverser_every_shape(&ch.intercept(interceptor_inject_trace_and_bearer)).await;
    assert_eq!(seen.load(Ordering::Relaxed), 4);
}

struct TenantEcho;

fn tenant_of<T>(request: Request<T>) -> Result<String, Status> {
    let Some(tenant) = request.extensions().get::<String>().cloned() else {
        return Err(Status::internal("missing tenant extension"));
    };
    let (_msg, parts) = request.into_message_and_parts();
    match parts.extensions().get::<String>() {
        Some(same) if same == &tenant => Ok(tenant),
        _ => Err(Status::internal("parts dropped tenant extension")),
    }
}

fn tenant_reply(tenant: String) -> Response<HelloReply> {
    Response::new(common::reply(&tenant))
}

fn tenant_stream(tenant: String) -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        tx.send(common::reply(&tenant)).await.ok();
    }));
    Response::new(stream)
}

impl Service for TenantEcho {
    const NAME: &'static str = "demo.TenantEcho";

    async fn call(&self, rpc: Rpc) {
        match rpc.method() {
            "Unary" => {
                rpc.unary(|request: Request<HelloRequest>| async move {
                    Ok(tenant_reply(tenant_of(request)?))
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(|request: Request<HelloRequest>| async move {
                    Ok(tenant_stream(tenant_of(request)?))
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(
                    |request: Request<pbrs_grpc::Streaming<HelloRequest>>| async move {
                        Ok(tenant_reply(tenant_of(request)?))
                    },
                )
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(
                    |request: Request<pbrs_grpc::Streaming<HelloRequest>>| async move {
                        Ok(tenant_stream(tenant_of(request)?))
                    },
                )
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

fn interceptor_attach_tenant(rpc: &mut Rpc) -> Result<(), Status> {
    let Some(tenant) = rpc.metadata().get("x-tenant").map(str::to_owned) else {
        return Err(Status::unauthenticated("missing x-tenant"));
    };
    rpc.extensions_mut().insert(tenant);
    Ok(())
}

fn stamp_tenant<T>(mut request: Request<T>) -> Request<T> {
    request
        .metadata_mut()
        .insert("x-tenant", "acme")
        .expect("metadata");
    request
}

async fn assert_tenant_echo(ch: &Channel) {
    let denied = ch
        .unary::<HelloRequest, HelloReply>("/demo.TenantEcho/Unary", Request::new(req("ignored")))
        .await
        .expect_err("unary");
    assert_eq!(denied.code(), Code::Unauthenticated);
    let denied = ch
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.TenantEcho/Server",
            Request::new(req("ignored")),
        )
        .await
        .expect_err("server-stream");
    assert_eq!(denied.code(), Code::Unauthenticated);
    let (tx, call) = ch
        .client_streaming::<HelloRequest, HelloReply>("/demo.TenantEcho/Client", Request::new(()));
    let denied = call.await.expect_err("client-stream");
    assert_eq!(denied.code(), Code::Unauthenticated);
    drop(tx);
    let (tx, call) = ch.bidi::<HelloRequest, HelloReply>("/demo.TenantEcho/Bidi", Request::new(()));
    let denied = call.await.expect_err("bidi");
    assert_eq!(denied.code(), Code::Unauthenticated);
    drop(tx);

    let reply = ch
        .unary::<HelloRequest, HelloReply>(
            "/demo.TenantEcho/Unary",
            stamp_tenant(Request::new(req("ignored"))),
        )
        .await
        .expect("unary")
        .into_inner();
    assert_eq!(name_of(&reply), "acme");

    let mut stream = ch
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.TenantEcho/Server",
            stamp_tenant(Request::new(req("ignored"))),
        )
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream.message().await.expect("item").expect("first");
    assert_eq!(name_of(&first), "acme");
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = ch.client_streaming::<HelloRequest, HelloReply>(
        "/demo.TenantEcho/Client",
        stamp_tenant(Request::new(())),
    );
    tx.close();
    let reply = call.await.expect("client-stream").into_inner();
    assert_eq!(name_of(&reply), "acme");

    let (tx, call) = ch
        .bidi::<HelloRequest, HelloReply>("/demo.TenantEcho/Bidi", stamp_tenant(Request::new(())));
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound.message().await.expect("item").expect("first");
    assert_eq!(name_of(&first), "acme");
    assert!(inbound.message().await.expect("end").is_none());
}

#[tokio::test]
async fn an_interceptor_can_attach_typed_state_the_handler_reads() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TenantEcho.intercept(interceptor_attach_tenant)).serve_listener(listener)
    })
    .await;
    assert_tenant_echo(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_interceptor_can_attach_typed_state_the_handler_reads() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TenantEcho.intercept(interceptor_attach_tenant)).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_tenant_echo(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_interceptor_can_attach_typed_state_the_handler_reads() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Server::new(TenantEcho.intercept(interceptor_attach_tenant)).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_tenant_echo(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_interceptor_can_attach_typed_state_the_handler_reads() {
    let (path, _guard, task) = start_unix(move |sock| {
        Server::new(TenantEcho.intercept(interceptor_attach_tenant)).serve_unix(sock)
    });
    assert_tenant_echo(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_interceptor_can_attach_typed_state_the_handler_reads() {
    let (client_io, server) = start_duplex(move |server_io| {
        Server::new(TenantEcho.intercept(interceptor_attach_tenant)).serve_connection(server_io)
    });
    assert_tenant_echo(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn router_interceptors_stack_in_declaration_order() {
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_listener(listener)
    })
    .await;

    assert_stack_rejects_auth_without_trace(&GreeterClient::new(channel(addr).await)).await;
    echo_every_shape(
        &GreeterClient::new(channel(addr).await).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_router_interceptors_stack_in_declaration_order() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(tls_channel(addr).await)).await;
    echo_every_shape(
        &GreeterClient::new(tls_channel(addr).await).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_router_interceptors_stack_in_declaration_order() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(
        tls_channel_with(addr, client_tls.clone()).await,
    ))
    .await;
    echo_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls).await)
            .intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_router_interceptors_stack_in_declaration_order() {
    let (path, _guard, task) = start_unix(move |sock| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_unix(sock)
    });
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(unix_channel(&path).await)).await;
    echo_every_shape(
        &GreeterClient::new(unix_channel(&path).await)
            .intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_router_interceptors_stack_in_declaration_order() {
    let (client_io, server) = start_duplex(move |server_io| {
        Router::new()
            .add_service(GreeterServer::new(Echo))
            .intercept(interceptor_require_trace)
            .intercept(require_bearer)
            .serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_stack_rejects_auth_without_trace(&GreeterClient::new(ch.clone())).await;
    echo_every_shape(
        &GreeterClient::new(ch).intercept(interceptor_inject_trace_and_bearer),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_the_authority() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let channel = channel(addr).await;
    let want = channel.authority().to_owned();
    let client = GreeterClient::new(channel).intercept(move |call: &mut Outgoing<'_>| {
        if call.authority() != want.as_str() {
            return Err(Status::internal(format!(
                "authority {} want {want}",
                call.authority()
            )));
        }
        Ok(())
    });
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_server_interceptor_sees_the_authority() {
    let (addr, listener) = bind().await;
    let want = addr.to_string();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                if rpc.authority() != Some(want.as_str()) {
                    return Err(Status::internal(format!(
                        "authority {:?} want {want}",
                        rpc.authority()
                    )));
                }
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

fn sees_http<T>(request: Request<T>) -> Result<T, Status> {
    let want_auth = format!(
        "127.0.0.1:{}",
        request
            .local_addr()
            .ok_or_else(|| Status::internal("missing local_addr"))?
            .port()
    );
    if request.authority() != Some(want_auth.as_str()) {
        return Err(Status::internal(format!(
            "authority {:?}",
            request.authority()
        )));
    }
    if request.scheme() != Some("http") {
        return Err(Status::internal(format!("scheme {:?}", request.scheme())));
    }
    if request.deadline().is_some() {
        return Err(Status::internal("no timeout, so no deadline Instant"));
    }
    if request.peer_cred().is_some() {
        return Err(Status::internal("tcp has no unix credentials"));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.authority() != Some(want_auth.as_str()) || parts.scheme() != Some("http") {
        return Err(Status::internal("parts dropped http identity"));
    }
    if parts.peer_cred().is_some() {
        return Err(Status::internal("parts invented unix credentials"));
    }
    Ok(msg)
}
