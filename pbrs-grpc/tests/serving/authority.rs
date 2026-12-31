use super::*;

fn origin_name() -> &'static str {
    "greeter.internal:50051"
}

fn interceptor_require_https_authority(want: String) -> impl Fn(&mut Rpc) -> Result<(), Status> {
    move |rpc: &mut Rpc| {
        if rpc.authority() != Some(want.as_str()) {
            return Err(Status::internal(format!(
                "authority {:?} want {want}",
                rpc.authority()
            )));
        }
        if rpc.scheme() != Some("https") {
            return Err(Status::internal(format!("scheme {:?}", rpc.scheme())));
        }
        Ok(())
    }
}

fn interceptor_require_client_https_authority(
    want: String,
) -> impl Fn(&mut Outgoing<'_>) -> Result<(), Status> {
    move |call: &mut Outgoing<'_>| {
        if call.authority() != want.as_str() {
            return Err(Status::internal(format!(
                "authority {} want {want}",
                call.authority()
            )));
        }
        if call.scheme() != "https" {
            return Err(Status::internal(format!("scheme {}", call.scheme())));
        }
        Ok(())
    }
}

async fn assert_tls_socket_authority_not_sni(channel: Channel, want: &str) {
    assert_eq!(channel.authority(), want);
    assert_eq!(channel.scheme(), "https");
    assert_ne!(
        channel.authority(),
        "localhost",
        "TLS :authority follows Target, not SNI"
    );
    let client = GreeterClient::new(channel);
    assert_eq!(client.authority(), want);
    assert_eq!(client.scheme(), "https");
    let client = client.intercept(interceptor_require_client_https_authority(want.to_owned()));
    echo_every_shape(&client, None).await;
}

#[tokio::test]
async fn tls_interceptors_see_socket_authority_not_sni() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let want = addr.to_string();
    let server_want = want.clone();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_https_authority(server_want))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    assert_tls_socket_authority_not_sni(tls_channel(addr).await, &want).await;
    task.abort();
}

#[tokio::test]
async fn mtls_interceptors_see_socket_authority_not_sni() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let want = addr.to_string();
    let server_want = want.clone();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_https_authority(server_want))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_tls_socket_authority_not_sni(tls_channel_with(addr, client_tls).await, &want).await;
    task.abort();
}

fn interceptor_require_origin(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.authority() != Some(origin_name()) {
        return Err(Status::internal(format!(
            "authority {:?} want {}",
            rpc.authority(),
            origin_name()
        )));
    }
    Ok(())
}

fn interceptor_require_client_origin(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if call.authority() != origin_name() {
        return Err(Status::internal(format!(
            "authority {} want {}",
            call.authority(),
            origin_name()
        )));
    }
    Ok(())
}

#[tokio::test]
async fn origin_is_the_authority_the_server_sees() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_origin)
            .serve_listener(listener)
    })
    .await;
    let channel = channel(addr).await.origin(origin_name()).expect("origin");
    assert_eq!(channel.authority(), origin_name());
    let client = GreeterClient::new(channel)
        .origin(origin_name())
        .expect("generated origin");
    assert_eq!(client.authority(), origin_name());
    let client = client.intercept(interceptor_require_client_origin);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn tls_origin_is_distinct_from_sni() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_origin)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let channel = tls_channel_with(addr, client_tls)
        .await
        .origin(origin_name())
        .expect("origin");
    assert_eq!(channel.authority(), origin_name());
    assert_eq!(channel.scheme(), "https");
    assert_ne!(channel.authority(), "localhost");
    let client = GreeterClient::new(channel).intercept(interceptor_require_client_origin);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_origin_is_distinct_from_sni() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_origin)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let channel = tls_channel_with(addr, client_tls)
        .await
        .origin(origin_name())
        .expect("origin");
    assert_eq!(channel.authority(), origin_name());
    let client = GreeterClient::new(channel).intercept(interceptor_require_client_origin);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_origin_replaces_localhost() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_origin)
            .serve_unix(sock)
    });
    let channel = unix_channel(&path)
        .await
        .origin(origin_name())
        .expect("origin");
    assert_eq!(channel.authority(), origin_name());
    let client = GreeterClient::new(channel).intercept(interceptor_require_client_origin);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_origin_replaces_the_constructor_authority() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(interceptor_require_origin)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io")
        .origin(origin_name())
        .expect("origin");
    assert_eq!(channel.authority(), origin_name());
    let client = GreeterClient::new(channel).intercept(interceptor_require_client_origin);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn origin_rejects_invalid_authority() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let err = channel(addr).await.origin("[").expect_err("invalid origin");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("invalid origin"),
        "{}",
        err.message()
    );
    task.abort();
}

#[tokio::test]
async fn http_and_unix_uris_reach_the_server() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::connect(format!("http://localhost:{}/ignored", addr.port()))
        .await
        .expect("http URI");
    assert_eq!(
        client.channel().authority(),
        format!("localhost:{}", addr.port())
    );
    echo_every_shape(&client, None).await;
    task.abort();

    #[cfg(unix)]
    {
        let dir = std::env::temp_dir().join(format!("pbrs-uri-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("grpc.sock");
        let listener = tokio::net::UnixListener::bind(&path).expect("bind");
        let task = tokio::spawn(GreeterServer::new(Echo).serve_unix_listener(listener));
        for uri in [
            format!("unix://{}", path.display()),
            format!("unix:{}", path.display()),
        ] {
            let client = GreeterClient::connect(uri.as_str()).await.expect("unix");
            echo_every_shape(&client, None).await;
            let endpoint = pbrs_grpc::Endpoint::from_shared(uri).expect("endpoint");
            let client = GreeterClient::new(endpoint.connect().await.expect("connect"));
            echo_every_shape(&client, None).await;
        }
        task.abort();
        std::fs::remove_dir_all(dir).ok();
    }
}

#[tokio::test]
async fn an_https_uri_verifies_its_host_with_the_chosen_roots() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let uri = format!("https://localhost:{}", addr.port());
    let public_roots = Channel::connect(uri.as_str())
        .await
        .expect_err("a private CA is not a public root");
    assert_eq!(public_roots.code(), Code::Unauthenticated, "{public_roots}");
    let ca = || ClientTls::ca("localhost", CA).expect("ca");
    let direct = Channel::connect_tls(uri.as_str(), ca()).await.expect("tls");
    let endpoint = pbrs_grpc::Endpoint::from_shared(uri)
        .and_then(|endpoint| endpoint.tls_config(ca()))
        .and_then(|endpoint| endpoint.user_agent("shop/1"))
        .expect("endpoint")
        .timeout(Duration::from_secs(30));
    let configured = endpoint.connect().await.expect("endpoint");
    assert_eq!(configured.rpc_timeout(), Some(Duration::from_secs(30)));
    assert!(configured.grpc_user_agent().starts_with("shop/1 "));
    for channel in [direct, configured] {
        assert_eq!(channel.scheme(), "https");
        echo_every_shape(&GreeterClient::new(channel), None).await;
    }
    task.abort();
}

#[test]
fn unsupported_schemes_are_permanent_errors() {
    for uri in [
        "dns:///localhost:50051",
        "PASSTHROUGH:///127.0.0.1:50051",
        "xds:///backend",
        "unix-abstract:///grpc.sock",
        "grpc://127.0.0.1:50051",
        "GRPCS://example.com:443",
    ] {
        let tls = ClientTls::webpki("localhost").expect("tls");
        for err in [
            Channel::connect_lazy(uri).expect_err(uri),
            Channel::connect_tls_lazy(uri, tls).expect_err(uri),
            GreeterClient::connect_lazy(uri).expect_err(uri),
        ] {
            assert_eq!(err.code(), Code::InvalidArgument, "{err}");
            assert!(!err.is_retryable(), "{err}");
        }
    }
}

#[tokio::test]
async fn an_origin_is_an_authority_and_not_a_uri() {
    let channel = Channel::connect_lazy("127.0.0.1:9").expect("lazy");
    for uri in ["https://example.com:443", "dns:///a:1", "unix:///tmp/a"] {
        let err = channel.clone().origin(uri).expect_err(uri);
        assert_eq!(err.code(), Code::InvalidArgument, "{err}");
        assert!(err.message().contains("invalid origin"), "{err}");
    }
}
