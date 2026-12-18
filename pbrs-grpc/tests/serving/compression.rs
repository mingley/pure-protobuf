use super::*;

fn gzip_router() -> Router {
    Router::new()
        .add_service(GreeterServer::new(Echo))
        .send_compressed()
}

async fn assert_router_gzips(ch: Channel) {
    assert_server_gzip_every_shape(&GreeterClient::new(ch)).await;
}

#[tokio::test]
async fn the_server_gzips_when_configured_and_the_client_accepts() {
    let (addr, task) = start_tcp(move |listener| gzip_router().serve_listener(listener)).await;
    assert_router_gzips(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_server_gzips_when_configured_and_the_client_accepts() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        gzip_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_router_gzips(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_server_gzips_when_configured_and_the_client_accepts() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        gzip_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_router_gzips(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_server_gzips_when_configured_and_the_client_accepts() {
    let (path, _guard, task) = start_unix(move |sock| gzip_router().serve_unix(sock));
    assert_router_gzips(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_server_gzips_when_configured_and_the_client_accepts() {
    let (client_io, server) =
        start_duplex(move |server_io| gzip_router().serve_connection(server_io));
    assert_router_gzips(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn server_send_compressed_gzips_streaming_send() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .send_compressed()
            .serve_listener(listener)
    })
    .await;
    let reply = GreeterClient::new(channel(addr).await)
        .server_hello(Request::new(req("ada")))
        .await
        .expect("stream");
    assert_eq!(
        reply.encoding(),
        Some("gzip"),
        "received stream must surface grpc-encoding"
    );
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(
        framed.compressed,
        "Server::send_compressed must gzip identity StreamSender::send frames"
    );
    assert_eq!(name_of(&framed.message), "ada");
    task.abort();
}

async fn assert_default_identity(ch: Channel) {
    assert_identity_encoding_every_shape(&GreeterClient::new(ch)).await;
}

#[tokio::test]
async fn identity_streaming_send_does_not_advertise_gzip() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    assert_default_identity(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_identity_streaming_send_does_not_advertise_gzip() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_default_identity(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_identity_streaming_send_does_not_advertise_gzip() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_default_identity(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_identity_streaming_send_does_not_advertise_gzip() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_default_identity(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_identity_streaming_send_does_not_advertise_gzip() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    assert_default_identity(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

async fn assert_client_gzips(ch: Channel) {
    gzip_every_shape(&GreeterClient::new(ch)).await;
}

#[tokio::test]
async fn the_client_gzips_when_configured() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(GzipProbe).serve_listener(listener)).await;
    assert_client_gzips(channel(addr).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn tls_client_gzips_when_configured() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_client_gzips(tls_channel(addr).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_gzips_when_configured() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_client_gzips(tls_channel_with(addr, client_tls).await.send_compressed()).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_gzips_when_configured() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(GzipProbe).serve_unix(sock));
    assert_client_gzips(unix_channel(&path).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_gzips_when_configured() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(GzipProbe).serve_connection(server_io));
    assert_client_gzips(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    )
    .await;
    server.abort();
}

struct OptOutGzip;

fn overlay_gzips<T>(request: &Request<T>) -> Result<(), Status> {
    if !request.compresses_outbound() {
        return Err(Status::internal("request overlay should gzip"));
    }
    if request.gzip_level() != 9 {
        return Err(Status::internal(format!(
            "request gzip_level {}",
            request.gzip_level()
        )));
    }
    if request.send_buffer_size() != pbrs_grpc::DEFAULT_MAX_SEND_BUFFER_SIZE {
        return Err(Status::internal(format!(
            "request send_buffer_size {}",
            request.send_buffer_size()
        )));
    }
    Ok(())
}

fn identity_reply(name: &str) -> Response<HelloReply> {
    let mut resp = Response::new(common::reply(name));
    resp.set_compress(false);
    resp
}

fn identity_stream(name: String) -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        tx.send(common::reply(name)).await.ok();
    }));
    let mut resp = Response::new(stream);
    resp.set_compress(false);
    resp
}

impl pbrs_grpc::Greeter for OptOutGzip {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        overlay_gzips(&request)?;
        Ok(identity_reply(&common::name_of_request(request.get_ref())))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        overlay_gzips(&request)?;
        Ok(identity_reply("ada"))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        overlay_gzips(&request)?;
        Ok(identity_stream(common::name_of_request(request.get_ref())))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        overlay_gzips(&request)?;
        Ok(identity_stream("ada".into()))
    }
}

fn interceptor_require_server_gzip(rpc: &mut Rpc) -> Result<(), Status> {
    if !rpc.compresses_outbound() {
        return Err(Status::internal("server overlay should gzip"));
    }
    if rpc.gzip_level() != 9 {
        return Err(Status::internal(format!(
            "rpc gzip_level {}",
            rpc.gzip_level()
        )));
    }
    if rpc.send_buffer_size() != pbrs_grpc::DEFAULT_MAX_SEND_BUFFER_SIZE {
        return Err(Status::internal(format!(
            "rpc send_buffer_size {}",
            rpc.send_buffer_size()
        )));
    }
    Ok(())
}

fn require_response_gzip_level(parts: &mut ResponseParts) -> Result<(), Status> {
    if parts.gzip_level() != 9 {
        return Err(Status::internal(format!(
            "response gzip_level {}",
            parts.gzip_level()
        )));
    }
    if !parts.compresses_outbound() {
        return Err(Status::internal("response compresses_outbound overlay"));
    }
    if !parts.accepts_gzip() {
        return Err(Status::internal("response accepts_gzip advertisement"));
    }
    if parts.deadline().is_none() {
        return Err(Status::internal("response deadline Instant"));
    }
    if parts.timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal("response timeout duration"));
    }
    if parts.limits() != Some(MessageLimits::default()) {
        return Err(Status::internal("response encode limits"));
    }
    if parts.peer_timeout().is_some() {
        return Err(Status::internal("response peer_timeout should be absent"));
    }
    if parts.rpc_timeout() != Some(Duration::from_secs(5)) {
        return Err(Status::internal("response rpc_timeout overlay"));
    }
    if !parts.accepts_compressed() {
        return Err(Status::internal("response accepts_compressed overlay"));
    }
    if parts.send_buffer_size() != Some(pbrs_grpc::DEFAULT_MAX_SEND_BUFFER_SIZE) {
        return Err(Status::internal("response send_buffer_size overlay"));
    }
    Ok(())
}

async fn assert_handler_gzip_opt_out(ch: Channel) {
    assert_identity_encoding_every_shape(&GreeterClient::new(ch)).await;
}

#[tokio::test]
async fn a_handler_can_opt_out_of_server_send_compressed() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(OptOutGzip)
            .send_compressed()
            .gzip_compression_level(9)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_require_server_gzip)
            .on_response(require_response_gzip_level)
            .serve_listener(listener)
    })
    .await;
    assert_handler_gzip_opt_out(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_handler_can_opt_out_of_server_send_compressed() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(OptOutGzip)
            .send_compressed()
            .gzip_compression_level(9)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_require_server_gzip)
            .on_response(require_response_gzip_level)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_handler_gzip_opt_out(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_handler_can_opt_out_of_server_send_compressed() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(OptOutGzip)
            .send_compressed()
            .gzip_compression_level(9)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_require_server_gzip)
            .on_response(require_response_gzip_level)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_handler_gzip_opt_out(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_handler_can_opt_out_of_server_send_compressed() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(OptOutGzip)
            .send_compressed()
            .gzip_compression_level(9)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_require_server_gzip)
            .on_response(require_response_gzip_level)
            .serve_unix(sock)
    });
    assert_handler_gzip_opt_out(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_handler_can_opt_out_of_server_send_compressed() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(OptOutGzip)
            .send_compressed()
            .gzip_compression_level(9)
            .timeout(Duration::from_secs(5))
            .intercept(interceptor_require_server_gzip)
            .on_response(require_response_gzip_level)
            .serve_connection(server_io)
    });
    assert_handler_gzip_opt_out(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn interceptor_require_accepts_gzip(rpc: &mut Rpc) -> Result<(), Status> {
    if !rpc.accepts_gzip() {
        return Err(Status::internal("rpc accepts_gzip"));
    }
    if !rpc.accepts_compressed() {
        return Err(Status::internal("rpc accepts_compressed"));
    }
    Ok(())
}

async fn assert_handler_sees_gzip_headers(identity: &GreeterClient, gzip: &GreeterClient) {
    assert!(!identity.compresses_outbound());
    assert!(gzip.compresses_outbound());

    let reply = identity
        .say_hello(Request::new(req("ada")))
        .await
        .expect("identity unary");
    assert!(
        reply.encoding().is_none(),
        "identity unary reply must not invent grpc-encoding"
    );
    assert_eq!(name_of(reply.get_ref()), "ada");

    let reply = gzip
        .say_hello(Request::new(req("ada")))
        .await
        .expect("gzip unary");
    assert!(
        reply.encoding().is_none(),
        "SeesGzip does not gzip the reply"
    );
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = identity.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("identity stream");
    assert!(
        reply.encoding().is_none(),
        "identity client-stream reply must not invent grpc-encoding"
    );
    assert_eq!(name_of(reply.get_ref()), "gzip");

    let (tx, call) = gzip.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send gzip");
    tx.close();
    let reply = call.await.expect("gzip stream");
    assert_eq!(name_of(reply.get_ref()), "gzip");

    let mut stream = identity
        .server_hello(Request::new(req("ada")))
        .await
        .expect("identity server-stream")
        .into_inner();
    let reply = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "ada");

    let mut stream = gzip
        .server_hello(Request::new(req("ada")))
        .await
        .expect("gzip server-stream")
        .into_inner();
    let reply = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "ada");

    let (tx, call) = identity.stream_hello(Request::new(()));
    assert!(!tx.compress());
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("identity bidi").into_inner();
    let reply = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "gzip");

    let (tx, call) = gzip.stream_hello(Request::new(()));
    assert!(tx.compress(), "channel overlay must stamp StreamSender");
    tx.send(req("ada")).await.expect("send gzip");
    tx.close();
    let mut inbound = call.await.expect("gzip bidi").into_inner();
    let reply = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "gzip");
}

#[tokio::test]
async fn a_handler_sees_gzip_headers_and_the_unary_compressed_flag() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_listener(listener)
    })
    .await;
    let identity = GreeterClient::new(channel(addr).await);
    let gzip = GreeterClient::new(channel(addr).await.send_compressed());
    assert_handler_sees_gzip_headers(&identity, &gzip).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_handler_sees_gzip_headers_and_the_unary_compressed_flag() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let identity = GreeterClient::new(tls_channel(addr).await);
    let gzip = GreeterClient::new(tls_channel(addr).await.send_compressed());
    assert_handler_sees_gzip_headers(&identity, &gzip).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_handler_sees_gzip_headers_and_the_unary_compressed_flag() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let identity = GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await);
    let gzip = GreeterClient::new(tls_channel_with(addr, client_tls).await.send_compressed());
    assert_handler_sees_gzip_headers(&identity, &gzip).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_handler_sees_gzip_headers_and_the_unary_compressed_flag() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_unix(sock)
    });
    let identity = GreeterClient::new(unix_channel(&path).await);
    let gzip = GreeterClient::new(unix_channel(&path).await.send_compressed());
    assert_handler_sees_gzip_headers(&identity, &gzip).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_handler_sees_gzip_headers_and_the_unary_compressed_flag() {
    let (identity_io, identity_server) = duplex_pair();
    let identity_task = tokio::spawn(async move {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_connection(identity_server)
            .await
            .ok();
    });
    let identity = GreeterClient::new(
        Channel::from_io(identity_io, "localhost")
            .await
            .expect("from_io identity"),
    );
    let (gzip_io, gzip_server) = duplex_pair();
    let gzip_task = tokio::spawn(async move {
        GreeterServer::new(SeesGzip)
            .intercept(interceptor_require_accepts_gzip)
            .serve_connection(gzip_server)
            .await
            .ok();
    });
    let gzip = GreeterClient::new(
        Channel::from_io(gzip_io, "localhost")
            .await
            .expect("from_io gzip")
            .send_compressed(),
    );
    assert_handler_sees_gzip_headers(&identity, &gzip).await;
    identity_task.abort();
    gzip_task.abort();
}
