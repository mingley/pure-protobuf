use super::*;

fn header_list_cap_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_header_list_size(1024))
}

fn header_list_cap_router() -> Router {
    Router::new()
        .max_header_list_size(1024)
        .add_service(GreeterServer::new(Echo))
}

#[tokio::test]
async fn header_list_config_and_router_refuse_oversize_metadata() {
    let (addr, task) =
        start_tcp(move |listener| header_list_cap_config().serve_listener(listener)).await;
    assert_header_flood_then_echo(
        GreeterClient::new(channel(addr).await),
        GreeterClient::new(channel(addr).await),
    )
    .await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| header_list_cap_router().serve_listener(listener)).await;
    assert_header_flood_then_echo(
        GreeterClient::new(channel(addr).await),
        GreeterClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_header_list_config_and_router_refuse_oversize_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel(addr).await),
        GreeterClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel(addr).await),
        GreeterClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_header_list_config_and_router_refuse_oversize_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        header_list_cap_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_header_flood_then_echo(
        GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_header_list_config_and_router_refuse_oversize_metadata() {
    let (path, _guard, task) = start_unix(move |sock| header_list_cap_config().serve_unix(sock));
    assert_header_flood_then_echo(
        GreeterClient::new(unix_channel(&path).await),
        GreeterClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| header_list_cap_router().serve_unix(sock));
    assert_header_flood_then_echo(
        GreeterClient::new(unix_channel(&path).await),
        GreeterClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_header_list_config_and_router_refuse_oversize_metadata() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        header_list_cap_config().serve_connection(s1).await.ok();
    });
    let flood = GreeterClient::new(Channel::from_io(c1, "localhost").await.expect("flood"));
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        header_list_cap_config().serve_connection(s2).await.ok();
    });
    let healthy = GreeterClient::new(Channel::from_io(c2, "localhost").await.expect("healthy"));
    assert_header_flood_then_echo(flood, healthy).await;
    server1.abort();
    server2.abort();
    let (c3, s3) = duplex_pair();
    let server3 = tokio::spawn(async move {
        header_list_cap_router().serve_connection(s3).await.ok();
    });
    let flood = GreeterClient::new(
        Channel::from_io(c3, "localhost")
            .await
            .expect("flood router"),
    );
    let (c4, s4) = duplex_pair();
    let server4 = tokio::spawn(async move {
        header_list_cap_router().serve_connection(s4).await.ok();
    });
    let healthy = GreeterClient::new(
        Channel::from_io(c4, "localhost")
            .await
            .expect("healthy router"),
    );
    assert_header_flood_then_echo(flood, healthy).await;
    server3.abort();
    server4.abort();
}

fn flood_meta<T>(mut resp: Response<T>) -> Response<T> {
    resp.metadata_mut()
        .insert("x-flood", "v".repeat(4096))
        .expect("meta");
    resp
}

/// Echoes like [`Echo`], but stamps oversize response headers.
struct FloodHeaders;

impl Greeter for FloodHeaders {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Ok(flood_meta(Response::new(common::reply(name_of_request(
            request.get_ref(),
        )))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut stream = request.into_inner();
        let mut names = Vec::new();
        while let Some(msg) = stream.message().await? {
            names.push(name_of_request(&msg));
        }
        Ok(flood_meta(Response::new(common::reply(names.join(",")))))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let name = name_of_request(request.get_ref());
        let (tx, stream) = pbrs_grpc::Streaming::channel(4);
        drop(tokio::spawn(async move {
            for part in name.split(',') {
                if tx.send(common::reply(part.to_string())).await.is_err() {
                    break;
                }
            }
        }));
        Ok(flood_meta(Response::new(stream)))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = pbrs_grpc::Streaming::channel(4);
        drop(tokio::spawn(async move {
            loop {
                match inbound.message().await {
                    Ok(Some(msg)) => {
                        if tx.send(common::reply(name_of_request(&msg))).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(status) => {
                        tx.fail(status).await;
                        break;
                    }
                }
            }
        }));
        Ok(flood_meta(Response::new(stream)))
    }
}

fn flood_headers_server() -> GreeterServer<FloodHeaders> {
    GreeterServer::new(FloodHeaders)
}

fn client_header_list_cap() -> ChannelConfig {
    ChannelConfig::new().max_header_list_size(1024)
}

async fn assert_capped_client_refuses_flood(client: &GreeterClient) {
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let err = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
}

async fn assert_client_header_list_cap(capped: GreeterClient, healthy: GreeterClient) {
    assert_capped_client_refuses_flood(&capped).await;
    echo_every_shape(&healthy, None).await;
}

#[tokio::test]
async fn channel_config_header_list_cap_refuses_oversize_response_metadata() {
    let (addr, task) =
        start_tcp(move |listener| flood_headers_server().serve_listener(listener)).await;
    assert_client_header_list_cap(
        GreeterClient::new(channel_cfg(addr, client_header_list_cap()).await),
        GreeterClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_channel_config_header_list_cap_refuses_oversize_response_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        flood_headers_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_client_header_list_cap(
        GreeterClient::new(
            tls_channel_cfg(addr, client_tls.clone(), client_header_list_cap()).await,
        ),
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_channel_config_header_list_cap_refuses_oversize_response_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        flood_headers_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_client_header_list_cap(
        GreeterClient::new(
            tls_channel_cfg(addr, client_tls.clone(), client_header_list_cap()).await,
        ),
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_channel_config_header_list_cap_refuses_oversize_response_metadata() {
    let (path, _guard, task) = start_unix(move |sock| flood_headers_server().serve_unix(sock));
    assert_client_header_list_cap(
        GreeterClient::new(unix_channel_with(&path, client_header_list_cap()).await),
        GreeterClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_channel_config_header_list_cap_refuses_oversize_response_metadata() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        flood_headers_server().serve_connection(s1).await.ok();
    });
    let capped = GreeterClient::new(
        Channel::from_io_with(c1, "localhost", client_header_list_cap())
            .await
            .expect("from_io capped"),
    );
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        flood_headers_server().serve_connection(s2).await.ok();
    });
    let healthy = GreeterClient::new(
        Channel::from_io(c2, "localhost")
            .await
            .expect("from_io healthy"),
    );
    assert_client_header_list_cap(capped, healthy).await;
    server1.abort();
    server2.abort();
}

fn reverser_header_list_cap() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).max_header_list_size(1024)
}

fn reverser_mtls_header_list_cap() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .max_header_list_size(1024)
}

fn flood_reverse() -> Request<HelloRequest> {
    let mut request = Request::new(req("stressed"));
    request
        .metadata_mut()
        .insert("x-flood", "v".repeat(4096))
        .expect("meta");
    request
}

async fn assert_reverser_header_flood_then_echo(flood: Channel, healthy: Channel) {
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        flood.unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", flood_reverse()),
    )
    .await;
    echo_reverser_every_shape(&healthy).await;
}

#[tokio::test]
async fn reverser_header_list_cap_refuses_oversize_metadata() {
    let (addr, task) =
        start_tcp(move |listener| reverser_header_list_cap().serve_listener(listener)).await;
    assert_reverser_header_flood_then_echo(channel(addr).await, channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_header_list_cap_refuses_oversize_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_header_list_cap().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_reverser_header_flood_then_echo(tls_channel(addr).await, tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_header_list_cap_refuses_oversize_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_header_list_cap().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_reverser_header_flood_then_echo(
        tls_channel_with(addr, client_tls.clone()).await,
        tls_channel_with(addr, client_tls).await,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_header_list_cap_refuses_oversize_metadata() {
    let (path, _guard, task) = start_unix(move |sock| reverser_header_list_cap().serve_unix(sock));
    assert_reverser_header_flood_then_echo(unix_channel(&path).await, unix_channel(&path).await)
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_header_list_cap_refuses_oversize_metadata() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        reverser_header_list_cap().serve_connection(s1).await.ok();
    });
    let flood = Channel::from_io(c1, "localhost")
        .await
        .expect("from_io flood");
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        reverser_header_list_cap().serve_connection(s2).await.ok();
    });
    let healthy = Channel::from_io(c2, "localhost")
        .await
        .expect("from_io healthy");
    assert_reverser_header_flood_then_echo(flood, healthy).await;
    server1.abort();
    server2.abort();
}
