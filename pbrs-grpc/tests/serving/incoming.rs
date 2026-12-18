use super::*;

struct OneIncoming<IO> {
    io: Option<IO>,
    remote: Option<SocketAddr>,
}

impl<IO> Incoming for OneIncoming<IO>
where
    IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    type Io = IO;

    fn accept(
        &mut self,
    ) -> impl std::future::Future<Output = pbrs_grpc::IncomingAccept<IO>> + Send {
        let io = self.io.take();
        let remote = self.remote;
        async move {
            match io {
                Some(io) => Some(Ok((io, remote))),
                None => std::future::pending().await,
            }
        }
    }
}

#[tokio::test]
async fn from_io_round_trips_without_tcp() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    let shown = format!("{channel:?}");
    assert!(shown.contains("endpoint: \"[REDACTED]\""), "{shown}");
    assert!(shown.contains("authority: \"[REDACTED]\""), "{shown}");
    assert!(!shown.contains("localhost"), "{shown}");
    assert!(!shown.contains("once"), "{shown}");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    server.abort();
}

#[tokio::test]
async fn from_io_send_compressed_gzips_every_shape() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .send_compressed()
            .serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io")
        .send_compressed();
    gzip_every_shape(&GreeterClient::new(channel)).await;
    server.abort();
}

#[tokio::test]
async fn from_io_interceptor_rejects_with_typed_status() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_greeter_blocked_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn from_io_client_interceptor_rejects_with_typed_status() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_greeter_blocked_every_shape(&client).await;
    server.abort();
}

#[tokio::test]
async fn from_io_client_interceptor_sees_every_shape_context() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_context)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(stamp_outgoing_context);
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test]
async fn tls_client_interceptor_sees_every_shape_context() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_context)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await).intercept(stamp_outgoing_context);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_interceptor_sees_every_shape_context() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_stamped_context)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(stamp_outgoing_context);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_authority_is_visible_to_interceptors() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.authority() != Some("my-svc") {
                    return Err(Status::internal(format!(
                        "server authority {:?}",
                        rpc.authority()
                    )));
                }
                if rpc.remote_addr().is_some() || rpc.local_addr().is_some() {
                    return Err(Status::internal("from_io must not invent TCP addrs"));
                }
                if rpc.peer_identity().is_some() {
                    return Err(Status::internal("from_io must not invent a TLS identity"));
                }
                if rpc.peer_cred().is_some() {
                    return Err(Status::internal("from_io must not invent unix credentials"));
                }
                if rpc.scheme() != Some("http") {
                    return Err(Status::internal(format!(
                        "from_io scheme {:?}",
                        rpc.scheme()
                    )));
                }
                Ok(())
            })
            .serve_connection(server_io)
            .await
            .ok();
    });
    let channel = Channel::from_io(client_io, "my-svc")
        .await
        .expect("from_io");
    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        if call.authority() != "my-svc" {
            return Err(Status::internal(format!(
                "client authority {}",
                call.authority()
            )));
        }
        Ok(())
    });
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test]
async fn from_io_https_scheme_is_visible_to_interceptors() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.scheme() != Some("https") {
                    return Err(Status::internal(format!(
                        "from_io https scheme {:?}",
                        rpc.scheme()
                    )));
                }
                if rpc.metadata().get("x-scheme") != Some("https") {
                    return Err(Status::internal(format!(
                        "x-scheme {:?}",
                        rpc.metadata().get("x-scheme")
                    )));
                }
                Ok(())
            })
            .serve_connection(server_io)
            .await
            .ok();
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_eq!(channel.scheme(), "http");
    let client = GreeterClient::new(channel).https_scheme();
    assert_eq!(client.scheme(), "https");
    assert_eq!(client.authority(), "localhost");
    assert_eq!(client.channel().scheme(), "https");
    assert!(
        client.grpc_user_agent().starts_with("pbrs-grpc/"),
        "{}",
        client.grpc_user_agent()
    );
    let client = client.intercept(|call: &mut Outgoing<'_>| {
        if call.scheme() != "https" {
            return Err(Status::internal(format!("scheme {}", call.scheme())));
        }
        let scheme = call.scheme();
        call.metadata_mut().set("x-scheme", scheme)?;
        Ok(())
    });
    echo_every_shape(&client, None).await;
    server.abort();
}

struct SeesFromIo {
    authority: &'static str,
    scheme: &'static str,
}

impl Greeter for SeesFromIo {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = sees_from_io(request, self.authority, self.scheme)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _ = sees_from_io(request, self.authority, self.scheme)?;
        Ok(Response::new(common::reply("ada")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let msg = sees_from_io(request, self.authority, self.scheme)?;
        Ok(echo_named_stream(common::name_of_request(&msg)))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _ = sees_from_io(request, self.authority, self.scheme)?;
        Ok(echo_named_stream("ada".into()))
    }
}

#[tokio::test]
async fn a_generated_handler_sees_from_io_identity() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(SeesFromIo {
            authority: "my-svc",
            scheme: "http",
        })
        .serve_connection(server_io)
        .await
        .ok();
    });
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "my-svc")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_generated_handler_sees_from_io_https_scheme() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(SeesFromIo {
            authority: "localhost",
            scheme: "https",
        })
        .serve_connection(server_io)
        .await
        .ok();
    });
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        )
        .https_scheme(),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn https_scheme_is_a_noop_on_tcp() {
    let (addr, listener) = bind().await;
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.scheme() != Some("http") {
                    return Err(Status::internal(format!("tcp scheme {:?}", rpc.scheme())));
                }
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });
    let channel = channel(addr).await.https_scheme();
    assert_eq!(channel.scheme(), "http");
    let want_authority = channel.authority().to_owned();
    let client = GreeterClient::new(channel);
    assert_eq!(client.scheme(), "http");
    assert_eq!(client.authority(), want_authority);
    assert!(
        client.grpc_user_agent().starts_with("pbrs-grpc/"),
        "{}",
        client.grpc_user_agent()
    );
    let client = client.intercept(|call: &mut Outgoing<'_>| {
        if call.scheme() != "http" {
            return Err(Status::internal(format!("scheme {}", call.scheme())));
        }
        Ok(())
    });
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_idle_close_cannot_redial() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io_with(
        client_io,
        "localhost",
        ChannelConfig::new().max_connection_idle(Duration::from_millis(80)),
    )
    .await
    .expect("from_io");
    let client = GreeterClient::new(channel);
    echo_every_shape(&client, None).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("idle close hung");
    server.abort();
}

#[tokio::test]
async fn from_io_cannot_redial() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    let client = GreeterClient::new(channel);
    echo_every_shape(&client, None).await;
    server.abort();
    let err = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match client.say_hello(Request::new(req("b"))).await {
                Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(e) => return e,
            }
        }
    })
    .await
    .expect("should become unavailable");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("once channel cannot redial");
}

#[tokio::test]
async fn serve_with_incoming_accepts_a_duplex() {
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_incoming(OneIncoming {
                io: Some(server_io),
                remote: None,
            })
            .await
            .ok();
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    server.abort();
}

#[tokio::test]
async fn incoming_default_peer_copies_the_accept_addr() {
    let remote: SocketAddr = "203.0.113.1:7".parse().expect("remote");
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                if rpc.remote_addr() != Some(remote) {
                    return Err(Status::internal(format!(
                        "remote {:?} want {remote}",
                        rpc.remote_addr()
                    )));
                }
                if rpc.local_addr().is_some() {
                    return Err(Status::internal(
                        "default Incoming must not invent local_addr",
                    ));
                }
                if rpc.peer_identity().is_some() {
                    return Err(Status::internal(
                        "default Incoming must not invent identity",
                    ));
                }
                if rpc.peer_cred().is_some() {
                    return Err(Status::internal(
                        "default Incoming must not invent peer_cred",
                    ));
                }
                if rpc.scheme() != Some("http") {
                    return Err(Status::internal(format!(
                        "default Incoming scheme {:?}",
                        rpc.scheme()
                    )));
                }
                Ok(())
            })
            .serve_with_incoming(OneIncoming {
                io: Some(server_io),
                remote: Some(remote),
            })
            .await
            .ok();
    });
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

struct StampedIncoming<IO> {
    io: Option<IO>,
    accept_remote: SocketAddr,
}

impl<IO> Incoming for StampedIncoming<IO>
where
    IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    type Io = IO;

    fn accept(
        &mut self,
    ) -> impl std::future::Future<Output = pbrs_grpc::IncomingAccept<IO>> + Send {
        let io = self.io.take();
        let remote = self.accept_remote;
        async move {
            match io {
                Some(io) => Some(Ok((io, Some(remote)))),
                None => std::future::pending().await,
            }
        }
    }

    fn peer(&self, io: &Self::Io, remote: Option<SocketAddr>) -> ConnectionInfo {
        let _ = (self, io, remote);
        ConnectionInfo::new()
            .with_remote_addr("192.0.2.1:8".parse().expect("remote"))
            .with_local_addr("127.0.0.1:9".parse().expect("local"))
            .with_peer_identity(PeerIdentity::from_der_certs([b"leaf"]).expect("leaf"))
            .with_peer_cred(PeerCred::new(42, 43, Some(44)))
            .with_scheme("https")
    }
}

#[tokio::test]
async fn incoming_peer_stamps_connection_facts() {
    struct SeesIncoming;

    impl Greeter for SeesIncoming {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let msg = sees_incoming(request)?;
            Ok(Response::new(common::reply(common::name_of_request(&msg))))
        }

        async fn client_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            let _ = sees_incoming(request)?;
            Ok(Response::new(common::reply("ada")))
        }

        async fn server_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let msg = sees_incoming(request)?;
            Ok(echo_named_stream(common::name_of_request(&msg)))
        }

        async fn stream_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let _ = sees_incoming(request)?;
            Ok(echo_named_stream("ada".into()))
        }
    }

    let accept_remote: SocketAddr = "203.0.113.1:7".parse().expect("accept");
    let (client_io, server_io) = duplex_pair();
    let server = tokio::spawn(async move {
        GreeterServer::new(SeesIncoming)
            .intercept(|rpc: &mut Rpc| {
                if rpc.remote_addr() != Some("192.0.2.1:8".parse().expect("remote")) {
                    return Err(Status::internal(format!(
                        "interceptor remote {:?}",
                        rpc.remote_addr()
                    )));
                }
                if rpc.local_addr() != Some("127.0.0.1:9".parse().expect("local")) {
                    return Err(Status::internal(format!(
                        "interceptor local {:?}",
                        rpc.local_addr()
                    )));
                }
                if rpc.peer_identity().and_then(|id| id.leaf()) != Some(b"leaf") {
                    return Err(Status::internal("interceptor missing identity"));
                }
                if rpc.peer_cred() != Some(PeerCred::new(42, 43, Some(44))) {
                    return Err(Status::internal(format!(
                        "interceptor cred {:?}",
                        rpc.peer_cred()
                    )));
                }
                if rpc.scheme() != Some("https") {
                    return Err(Status::internal(format!(
                        "interceptor scheme {:?}",
                        rpc.scheme()
                    )));
                }
                let shown = format!("{rpc:?}");
                for field in [
                    "remote_addr",
                    "local_addr",
                    "peer_identity",
                    "peer_cred",
                    "scheme",
                    "encoding",
                    "authority",
                ] {
                    if !shown.contains(&format!("{field}: Some(\"[REDACTED]\")")) {
                        return Err(Status::internal(format!("rpc debug {shown}")));
                    }
                }
                if !shown.contains("path: \"[REDACTED]\"")
                    || shown.contains("192.0.2.1:8")
                    || shown.contains("127.0.0.1:9")
                    || shown.contains("uid: 42")
                    || shown.contains("PeerIdentity")
                    || shown.contains("scheme: Some(\"https\")")
                    || shown.contains("encoding: Some(\"gzip\")")
                {
                    return Err(Status::internal(format!("rpc debug leaked {shown}")));
                }
                for config in [
                    DiagnosticConfig::new().with_raw_identity(true),
                    DiagnosticConfig::new().with_consent(true),
                ] {
                    rpc.set_diagnostic_config(config);
                    if !format!("{rpc:?}").contains("peer_cred: Some(\"[REDACTED]\")") {
                        return Err(Status::internal("rpc debug bypassed consent"));
                    }
                }
                rpc.set_diagnostic_config(
                    DiagnosticConfig::new()
                        .with_consent(true)
                        .with_raw_identity(true)
                        .with_max_value_length(128),
                );
                let shown = format!("{rpc:?}");
                if !shown.contains(&format!("path: {:?}", rpc.path())) {
                    return Err(Status::internal(format!("rpc consent path {shown}")));
                }
                for expected in [
                    "remote_addr: Some(\"192.0.2.1:8\")",
                    "local_addr: Some(\"127.0.0.1:9\")",
                    "peer_identity: Some(\"PeerIdentity { certificates: 1 }\")",
                    "uid: 42",
                    "gid: 43",
                    "pid: Some(44)",
                    "scheme: Some(\"https\")",
                    "encoding: Some(\"gzip\")",
                ] {
                    if !shown.contains(expected) {
                        return Err(Status::internal(format!("rpc consent debug {shown}")));
                    }
                }
                rpc.set_diagnostic_config(
                    DiagnosticConfig::new()
                        .with_consent(true)
                        .with_raw_identity(true)
                        .with_max_value_length(6),
                );
                let shown = format!("{rpc:?}");
                if !shown.contains("remote_addr: Some(\"192.0.... [TRUNCATED]\")")
                    || !shown.contains("peer_cred: Some(\"PeerCr... [TRUNCATED]\")")
                    || shown.contains("192.0.2.1:8")
                    || shown.contains("uid: 42")
                {
                    return Err(Status::internal(format!("rpc bounded debug {shown}")));
                }
                Ok(())
            })
            .serve_with_incoming(StampedIncoming {
                io: Some(server_io),
                accept_remote,
            })
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    );
    echo_every_shape(&client, None).await;
    server.abort();
}

fn sees_from_io<T>(request: Request<T>, want_auth: &str, want_scheme: &str) -> Result<T, Status> {
    if request.remote_addr().is_some() || request.local_addr().is_some() {
        return Err(Status::internal("from_io must not invent TCP addrs"));
    }
    if request.peer_identity().is_some() {
        return Err(Status::internal("from_io must not invent a TLS identity"));
    }
    if request.peer_cred().is_some() {
        return Err(Status::internal("from_io must not invent unix credentials"));
    }
    if request.authority() != Some(want_auth) {
        return Err(Status::internal(format!(
            "authority {:?}",
            request.authority()
        )));
    }
    if request.scheme() != Some(want_scheme) {
        return Err(Status::internal(format!("scheme {:?}", request.scheme())));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.authority() != Some(want_auth) || parts.scheme() != Some(want_scheme) {
        return Err(Status::internal("parts dropped from_io identity"));
    }
    if parts.remote_addr().is_some()
        || parts.local_addr().is_some()
        || parts.peer_identity().is_some()
        || parts.peer_cred().is_some()
    {
        return Err(Status::internal("parts invented peer facts"));
    }
    Ok(msg)
}

fn sees_incoming<T: std::fmt::Debug>(request: Request<T>) -> Result<T, Status> {
    let want_remote: SocketAddr = "192.0.2.1:8".parse().expect("remote");
    let want_local: SocketAddr = "127.0.0.1:9".parse().expect("local");
    let want_cred = PeerCred::new(42, 43, Some(44));
    if request.remote_addr() != Some(want_remote) {
        return Err(Status::internal(format!(
            "remote {:?}",
            request.remote_addr()
        )));
    }
    if request.local_addr() != Some(want_local) {
        return Err(Status::internal(format!(
            "local {:?}",
            request.local_addr()
        )));
    }
    if request.peer_identity().and_then(|id| id.leaf()) != Some(b"leaf") {
        return Err(Status::internal("missing stamped identity"));
    }
    if request.peer_cred() != Some(want_cred) {
        return Err(Status::internal(format!("cred {:?}", request.peer_cred())));
    }
    if request.scheme() != Some("https") {
        return Err(Status::internal(format!("scheme {:?}", request.scheme())));
    }
    let shown_request = format!("{request:?}");
    let (msg, parts) = request.into_message_and_parts();
    let shown_parts = format!("{parts:?}");
    for shown in [&shown_request, &shown_parts] {
        for expected in [
            "remote_addr: Some(\"192.0.... [TRUNCATED]\")",
            "local_addr: Some(\"127.0.... [TRUNCATED]\")",
            "peer_identity: Some(\"PeerId... [TRUNCATED]\")",
            "peer_cred: Some(\"PeerCr... [TRUNCATED]\")",
            "encoding: Some(\"gzip\")",
        ] {
            if !shown.contains(expected) {
                return Err(Status::internal(format!("handler bounded debug {shown}")));
            }
        }
        if shown.contains("192.0.2.1:8") || shown.contains("uid: 42") {
            return Err(Status::internal(format!("handler debug leaked {shown}")));
        }
    }
    if parts.remote_addr() != Some(want_remote)
        || parts.local_addr() != Some(want_local)
        || parts.peer_identity().and_then(|id| id.leaf()) != Some(b"leaf")
        || parts.peer_cred() != Some(want_cred)
        || parts.scheme() != Some("https")
    {
        return Err(Status::internal("parts dropped Incoming::peer facts"));
    }
    Ok(msg)
}
