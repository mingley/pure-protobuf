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

#[test]
fn tonic_channel_uri_is_invalid_argument_not_unavailable() {
    for uri in [
        "https://example.com:443",
        "http://127.0.0.1:50051",
        "unix:///tmp/grpc.sock",
        "HTTPS://EXAMPLE.COM:443",
        "HTTP://127.0.0.1:50051",
    ] {
        let err = Channel::connect_lazy(uri).expect_err(uri);
        assert_eq!(err.code(), Code::InvalidArgument, "{err}");
        assert!(
            err.message().contains("not a tonic http://"),
            "{}",
            err.message()
        );
        assert!(
            !err.is_retryable(),
            "URI-shaped Target must not look retryable: {err}"
        );
        assert!(
            !err.message().contains("not a grpc://"),
            "{}",
            err.message()
        );
    }
    let tls = ClientTls::webpki("localhost").expect("tls");
    let err = Channel::connect_tls_lazy("https://example.com:443", tls).expect_err("tls uri");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let err = GreeterClient::connect_lazy("https://example.com:443").expect_err("generated");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let channel = Channel::connect_lazy("127.0.0.1:9").expect("lazy");
    let err = channel
        .origin("https://example.com:443")
        .expect_err("origin uri");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("invalid origin"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a tonic http://"),
        "{}",
        err.message()
    );
}

#[test]
fn grpc_go_resolver_uri_is_invalid_argument_not_unavailable() {
    for uri in [
        "dns:///localhost:50051",
        "passthrough:///127.0.0.1:50051",
        "xds:///backend",
        "DNS:///example.com:443",
        "PASSTHROUGH:///127.0.0.1:50051",
        "XDS:///backend",
    ] {
        let err = Channel::connect_lazy(uri).expect_err(uri);
        assert_eq!(err.code(), Code::InvalidArgument, "{err}");
        assert!(
            err.message().contains("not a grpc-go dns:///"),
            "{}",
            err.message()
        );
        assert!(
            !err.message().contains("not a tonic http://"),
            "{}",
            err.message()
        );
        assert!(
            !err.is_retryable(),
            "resolver URI Target must not look retryable: {err}"
        );
        assert!(
            !err.message().contains("not a grpc://"),
            "{}",
            err.message()
        );
    }
    let tls = ClientTls::webpki("localhost").expect("tls");
    let err = Channel::connect_tls_lazy("dns:///localhost:50051", tls).expect_err("tls dns");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("not a grpc-go dns:///"),
        "{}",
        err.message()
    );
    let err = GreeterClient::connect_lazy("dns:///localhost:50051").expect_err("generated");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let err = Channel::connect_lazy("https://example.com:443").expect_err("tonic");
    assert!(
        err.message().contains("not a tonic http://"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc-go dns:///"),
        "{}",
        err.message()
    );
    let channel = Channel::connect_lazy("127.0.0.1:9").expect("lazy");
    let err = channel
        .origin("dns:///localhost:50051")
        .expect_err("origin dns");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("invalid origin"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc-go dns:///"),
        "{}",
        err.message()
    );
}

#[test]
fn grpc_go_unix_abstract_uri_is_invalid_argument_not_unavailable() {
    for uri in [
        "unix-abstract:///grpc.sock",
        "unix-abstract://localhost/grpc.sock",
        "UNIX-ABSTRACT:///grpc.sock",
    ] {
        let err = Channel::connect_lazy(uri).expect_err(uri);
        assert_eq!(err.code(), Code::InvalidArgument, "{err}");
        assert!(
            err.message().contains("not a grpc-go unix-abstract://"),
            "{}",
            err.message()
        );
        assert!(
            !err.message().contains("not a tonic http://"),
            "{}",
            err.message()
        );
        assert!(
            !err.message().contains("not a grpc-go dns:///"),
            "{}",
            err.message()
        );
        assert!(
            !err.is_retryable(),
            "abstract-socket URI Target must not look retryable: {err}"
        );
        assert!(
            !err.message().contains("not a grpc://"),
            "{}",
            err.message()
        );
    }
    let tls = ClientTls::webpki("localhost").expect("tls");
    let err =
        Channel::connect_tls_lazy("unix-abstract:///grpc.sock", tls).expect_err("tls abstract");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("not a grpc-go unix-abstract://"),
        "{}",
        err.message()
    );
    let err = GreeterClient::connect_lazy("unix-abstract:///grpc.sock").expect_err("generated");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let err = Channel::connect_lazy("unix:///tmp/grpc.sock").expect_err("tonic unix");
    assert!(
        err.message().contains("not a tonic http://"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc-go unix-abstract://"),
        "{}",
        err.message()
    );
    let channel = Channel::connect_lazy("127.0.0.1:9").expect("lazy");
    let err = channel
        .origin("unix-abstract:///grpc.sock")
        .expect_err("origin abstract");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("invalid origin"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc-go unix-abstract://"),
        "{}",
        err.message()
    );
}

#[test]
fn grpc_scheme_uri_is_invalid_argument_not_unavailable() {
    for uri in [
        "grpc://127.0.0.1:50051",
        "grpcs://example.com:443",
        "GRPC://localhost:50051",
        "GRPCS://example.com:443",
    ] {
        let err = Channel::connect_lazy(uri).expect_err(uri);
        assert_eq!(err.code(), Code::InvalidArgument, "{err}");
        assert!(err.message().contains("not a grpc://"), "{}", err.message());
        assert!(
            !err.message().contains("not a tonic http://"),
            "{}",
            err.message()
        );
        assert!(
            !err.message().contains("not a grpc-go dns:///"),
            "{}",
            err.message()
        );
        assert!(
            !err.message().contains("not a grpc-go unix-abstract://"),
            "{}",
            err.message()
        );
        assert!(
            !err.is_retryable(),
            "grpc:// Target must not look retryable: {err}"
        );
    }
    let tls = ClientTls::webpki("localhost").expect("tls");
    let err = Channel::connect_tls_lazy("grpcs://example.com:443", tls).expect_err("tls grpcs");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(err.message().contains("not a grpc://"), "{}", err.message());
    let err = GreeterClient::connect_lazy("grpc://127.0.0.1:50051").expect_err("generated");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    let err = Channel::connect_lazy("https://example.com:443").expect_err("tonic https");
    assert!(
        err.message().contains("not a tonic http://"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc://"),
        "{}",
        err.message()
    );
    let channel = Channel::connect_lazy("127.0.0.1:9").expect("lazy");
    let err = channel
        .origin("grpc://127.0.0.1:50051")
        .expect_err("origin grpc");
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(
        err.message().contains("invalid origin"),
        "{}",
        err.message()
    );
    assert!(
        !err.message().contains("not a grpc://"),
        "{}",
        err.message()
    );
}
