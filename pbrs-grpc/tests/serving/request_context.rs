use super::*;

fn take_interceptor_deadline_cap<T>(request: Request<T>) -> Result<T, Status> {
    let timeout = request
        .timeout()
        .ok_or_else(|| Status::internal("missing timeout duration"))?;
    if timeout != Duration::from_millis(20) {
        return Err(Status::internal(format!(
            "stamped timeout {timeout:?} is not the interceptor cap"
        )));
    }
    let peer = request
        .peer_timeout()
        .ok_or_else(|| Status::internal("missing client grpc-timeout"))?;
    if peer != Duration::from_secs(5) {
        return Err(Status::internal(format!(
            "peer timeout {peer:?} is not the client's 5s"
        )));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.timeout() != Some(timeout) {
        return Err(Status::internal("parts timeout must match Request"));
    }
    if parts.peer_timeout() != Some(peer) {
        return Err(Status::internal("parts peer_timeout must match Request"));
    }
    if parts.rpc_timeout().is_some() {
        return Err(Status::internal("no server timeout overlay on this test"));
    }
    let deadline = parts
        .deadline()
        .ok_or_else(|| Status::internal("missing deadline Instant"))?;
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    if left > Duration::from_millis(50) {
        return Err(Status::internal(format!(
            "remaining {left:?} looks like the client 5s, not the interceptor cap"
        )));
    }
    Ok(msg)
}

fn interceptor_check_peer_and_tighten(rpc: &mut Rpc) -> Result<(), Status> {
    let peer = rpc.peer_timeout();
    if peer != Some(Duration::from_secs(5)) {
        return Err(Status::internal(format!("rpc peer timeout {peer:?}")));
    }
    rpc.set_timeout(Duration::from_millis(20));
    Ok(())
}

struct SeesCap;

impl Greeter for SeesCap {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = take_interceptor_deadline_cap(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _ = take_interceptor_deadline_cap(request)?;
        Ok(Response::new(common::reply("ok")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_interceptor_deadline_cap(request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_interceptor_deadline_cap(request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

async fn assert_handler_sees_interceptor_deadline(client: &GreeterClient) {
    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_secs(5));
    let reply = client
        .say_hello(request)
        .await
        .unwrap_or_else(|status| panic!("unary: {:?}: {}", status.code(), status.message()));
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_secs(5));
    let _ = client.server_hello(request).await.unwrap_or_else(|status| {
        panic!("server-stream: {:?}: {}", status.code(), status.message())
    });

    let mut request = Request::new(());
    request.set_timeout(Duration::from_secs(5));
    let (tx, call) = client.client_hello(request);
    tx.close();
    let _ = call.await.unwrap_or_else(|status| {
        panic!("client-stream: {:?}: {}", status.code(), status.message())
    });

    let mut request = Request::new(());
    request.set_timeout(Duration::from_secs(5));
    let (tx, call) = client.stream_hello(request);
    tx.close();
    let _ = call
        .await
        .unwrap_or_else(|status| panic!("bidi: {:?}: {}", status.code(), status.message()));
}

#[tokio::test(start_paused = true)]
async fn a_handler_sees_the_interceptor_deadline_on_request() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesCap)
            .intercept(interceptor_check_peer_and_tighten)
            .serve_listener(listener)
    })
    .await;
    drive_frozen_fixture(
        assert_handler_sees_interceptor_deadline(&GreeterClient::new(
            drive_frozen_fixture(channel(addr), "TCP connect").await,
        )),
        "four interceptor-cap calls",
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_tls_handler_sees_the_interceptor_deadline_on_request() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesCap)
            .intercept(interceptor_check_peer_and_tighten)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    drive_frozen_fixture(
        assert_handler_sees_interceptor_deadline(&GreeterClient::new(
            drive_frozen_fixture(tls_channel(addr), "TLS connect").await,
        )),
        "four interceptor-cap calls",
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn an_mtls_handler_sees_the_interceptor_deadline_on_request() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesCap)
            .intercept(interceptor_check_peer_and_tighten)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    drive_frozen_fixture(
        assert_handler_sees_interceptor_deadline(&GreeterClient::new(
            drive_frozen_fixture(tls_channel_with(addr, client_tls), "mTLS connect").await,
        )),
        "four interceptor-cap calls",
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn a_unix_handler_sees_the_interceptor_deadline_on_request() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesCap)
            .intercept(interceptor_check_peer_and_tighten)
            .serve_unix(sock)
    });
    await_fixture_unix_listener(&path).await;
    drive_frozen_fixture(
        assert_handler_sees_interceptor_deadline(&GreeterClient::new(
            drive_frozen_fixture(unix_channel(&path), "Unix connect").await,
        )),
        "four interceptor-cap calls",
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_from_io_handler_sees_the_interceptor_deadline_on_request() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesCap)
            .intercept(interceptor_check_peer_and_tighten)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        drive_frozen_fixture(Channel::from_io(client_io, "localhost"), "from_io connect")
            .await
            .expect("from_io"),
    );
    drive_frozen_fixture(
        assert_handler_sees_interceptor_deadline(&client),
        "four interceptor-cap calls",
    )
    .await;
    server.abort();
}

fn interceptor_require_rpc_limits(rpc: &mut Rpc) -> Result<(), Status> {
    let want = test_message_limits();
    if rpc.limits() != want {
        return Err(Status::internal(format!("rpc limits {:?}", rpc.limits())));
    }
    Ok(())
}

fn take_handler_limits<T>(request: Request<T>) -> Result<T, Status> {
    let want = test_message_limits();
    if request.limits() != Some(want) {
        return Err(Status::internal(format!("limits {:?}", request.limits())));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.limits() != Some(want) {
        return Err(Status::internal(format!(
            "parts limits {:?}",
            parts.limits()
        )));
    }
    Ok(msg)
}

struct SeesLimits;

impl Greeter for SeesLimits {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = take_handler_limits(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _ = take_handler_limits(request)?;
        Ok(Response::new(common::reply("ok")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_handler_limits(request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_handler_limits(request)?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

async fn assert_handler_sees_message_limits(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let _ = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("client-stream");
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("bidi");
    assert!(Request::new(req("ada")).limits().is_none());
}

#[tokio::test]
async fn interceptors_and_handlers_see_message_limits() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesLimits)
            .max_decoding_message_size(16)
            .max_encoding_message_size(32)
            .intercept(interceptor_require_rpc_limits)
            .serve_listener(listener)
    })
    .await;
    assert_handler_sees_message_limits(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_interceptors_and_handlers_see_message_limits() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesLimits)
            .max_decoding_message_size(16)
            .max_encoding_message_size(32)
            .intercept(interceptor_require_rpc_limits)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_handler_sees_message_limits(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_interceptors_and_handlers_see_message_limits() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesLimits)
            .max_decoding_message_size(16)
            .max_encoding_message_size(32)
            .intercept(interceptor_require_rpc_limits)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_handler_sees_message_limits(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_interceptors_and_handlers_see_message_limits() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesLimits)
            .max_decoding_message_size(16)
            .max_encoding_message_size(32)
            .intercept(interceptor_require_rpc_limits)
            .serve_unix(sock)
    });
    assert_handler_sees_message_limits(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_interceptors_and_handlers_see_message_limits() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesLimits)
            .max_decoding_message_size(16)
            .max_encoding_message_size(32)
            .intercept(interceptor_require_rpc_limits)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_handler_sees_message_limits(&client).await;
    server.abort();
}

fn interceptor_require_greeter_path(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.service() != "helloworld.Greeter" {
        return Err(Status::internal(format!("rpc service {}", rpc.service())));
    }
    let want = format!("/helloworld.Greeter/{}", rpc.method());
    if rpc.path() != want {
        return Err(Status::internal(format!(
            "rpc path {} != {want}",
            rpc.path()
        )));
    }
    Ok(())
}

fn check_handler_path<T>(
    request: &Request<T>,
    want_path: &str,
    want_method: &str,
) -> Result<(), Status> {
    if request.path() != Some(want_path) {
        return Err(Status::internal(format!("path {:?}", request.path())));
    }
    if request.service() != Some("helloworld.Greeter") {
        return Err(Status::internal(format!("service {:?}", request.service())));
    }
    if request.method() != Some(want_method) {
        return Err(Status::internal(format!("method {:?}", request.method())));
    }
    Ok(())
}

fn take_handler_path<T>(
    request: Request<T>,
    want_path: &'static str,
    want_method: &'static str,
) -> Result<T, Status> {
    check_handler_path(&request, want_path, want_method)?;
    let (msg, parts) = request.into_message_and_parts();
    if parts.path() != Some(want_path) {
        return Err(Status::internal(format!("parts path {:?}", parts.path())));
    }
    if parts.service() != Some("helloworld.Greeter") {
        return Err(Status::internal(format!(
            "parts service {:?}",
            parts.service()
        )));
    }
    if parts.method() != Some(want_method) {
        return Err(Status::internal(format!(
            "parts method {:?}",
            parts.method()
        )));
    }
    Ok(msg)
}

struct SeesPath;

impl Greeter for SeesPath {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = take_handler_path(request, "/helloworld.Greeter/SayHello", "SayHello")?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _ = take_handler_path(request, "/helloworld.Greeter/ClientHello", "ClientHello")?;
        let mut reply = HelloReply::new();
        reply.set_message("path");
        Ok(Response::new(reply))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_handler_path(request, "/helloworld.Greeter/ServerHello", "ServerHello")?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = take_handler_path(request, "/helloworld.Greeter/StreamHello", "StreamHello")?;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

async fn assert_handler_sees_method_path(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let _ = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "path");
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("bidi");
    assert!(Request::new(req("ada")).path().is_none());
    assert!(Request::new(req("ada")).service().is_none());
    assert!(Request::new(req("ada")).method().is_none());
}

#[tokio::test]
async fn interceptors_and_handlers_see_the_method_path() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesPath)
            .intercept(interceptor_require_greeter_path)
            .serve_listener(listener)
    })
    .await;
    assert_handler_sees_method_path(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_interceptors_and_handlers_see_the_method_path() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesPath)
            .intercept(interceptor_require_greeter_path)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_handler_sees_method_path(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_interceptors_and_handlers_see_the_method_path() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesPath)
            .intercept(interceptor_require_greeter_path)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_handler_sees_method_path(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_interceptors_and_handlers_see_the_method_path() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesPath)
            .intercept(interceptor_require_greeter_path)
            .serve_unix(sock)
    });
    assert_handler_sees_method_path(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_interceptors_and_handlers_see_the_method_path() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesPath)
            .intercept(interceptor_require_greeter_path)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_handler_sees_method_path(&client).await;
    server.abort();
}
